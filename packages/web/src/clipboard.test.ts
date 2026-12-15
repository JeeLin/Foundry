import { afterEach, describe, expect, it, vi } from 'vitest'
import { copyText } from './clipboard'

const originalClipboard = Object.getOwnPropertyDescriptor(navigator, 'clipboard')
const originalExecCommand = Object.getOwnPropertyDescriptor(document, 'execCommand')

function setClipboard(writeText: ((text: string) => Promise<void>) | undefined): void {
  if (writeText === undefined) {
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: undefined })
    return
  }
  Object.defineProperty(navigator, 'clipboard', {
    configurable: true,
    value: { writeText: vi.fn(writeText) },
  })
}

function setExecCommand(impl: ((command: string) => boolean) | undefined): void {
  if (impl === undefined) {
    Object.defineProperty(document, 'execCommand', { configurable: true, value: undefined })
    return
  }
  Object.defineProperty(document, 'execCommand', { configurable: true, value: vi.fn(impl) })
}

afterEach(() => {
  if (originalClipboard !== undefined) {
    Object.defineProperty(navigator, 'clipboard', originalClipboard)
  } else {
    Reflect.deleteProperty(navigator, 'clipboard')
  }
  if (originalExecCommand !== undefined) {
    Object.defineProperty(document, 'execCommand', originalExecCommand)
  } else {
    Reflect.deleteProperty(document, 'execCommand')
  }
  document.body.innerHTML = ''
  vi.restoreAllMocks()
})

describe('copyText', () => {
  it('prefers the async clipboard in secure contexts', async () => {
    setClipboard(async () => {})
    setExecCommand(() => true)

    await expect(copyText('hello')).resolves.toBe('clipboard')
    expect(navigator.clipboard?.writeText).toHaveBeenCalledWith('hello')
    expect(document.execCommand).not.toHaveBeenCalled()
    expect(document.body.querySelector('textarea')).toBeNull()
  })

  it('falls back to execCommand when the clipboard API is absent (HTTP)', async () => {
    setClipboard(undefined)
    setExecCommand((command) => command === 'copy')

    await expect(copyText('hello')).resolves.toBe('fallback')
    expect(document.execCommand).toHaveBeenCalledWith('copy')
    expect(document.body.querySelector('textarea')).toBeNull()
  })

  it('falls back to execCommand when the clipboard write is rejected', async () => {
    setClipboard(async () => {
      throw new Error('denied')
    })
    setExecCommand(() => true)

    await expect(copyText('hello')).resolves.toBe('fallback')
    expect(document.execCommand).toHaveBeenCalledWith('copy')
  })

  it('leaves the text selected when execCommand is unavailable', async () => {
    setClipboard(undefined)
    setExecCommand(undefined)

    await expect(copyText('hello')).resolves.toBe('selected')
    const textarea = document.body.querySelector('textarea')
    expect(textarea).not.toBeNull()
    expect((textarea as HTMLTextAreaElement).value).toBe('hello')
    expect(textarea?.selectionStart).toBe(0)
    expect(textarea?.selectionEnd).toBe('hello'.length)
  })

  it('leaves the text selected when execCommand returns false', async () => {
    setClipboard(undefined)
    setExecCommand(() => false)

    await expect(copyText('hello')).resolves.toBe('selected')
    expect(document.body.querySelector('textarea')).not.toBeNull()
  })

  it('clears a previous selection-only fallback on the next copy', async () => {
    setClipboard(undefined)
    setExecCommand(undefined)
    await expect(copyText('first')).resolves.toBe('selected')
    expect(document.body.querySelectorAll('textarea')).toHaveLength(1)

    setClipboard(async () => {})
    await expect(copyText('second')).resolves.toBe('clipboard')
    expect(document.body.querySelectorAll('textarea')).toHaveLength(0)
    expect(navigator.clipboard?.writeText).toHaveBeenCalledWith('second')
  })

  it('leaves the text selected when execCommand throws', async () => {
    setClipboard(undefined)
    setExecCommand(() => {
      throw new Error('denied')
    })

    await expect(copyText('hello')).resolves.toBe('selected')
    expect(document.body.querySelector('textarea')).not.toBeNull()
  })

  it('reports failed when the DOM cannot create the fallback textarea', async () => {
    setClipboard(undefined)
    setExecCommand(() => true)
    vi.spyOn(document, 'createElement').mockImplementation(() => {
      throw new Error('no DOM')
    })

    await expect(copyText('hello')).resolves.toBe('failed')
  })
})
