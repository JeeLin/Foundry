import { Terminal } from '@xterm/xterm'
import { FitAddon } from '@xterm/addon-fit'
import '@xterm/xterm/css/xterm.css'

export type TerminalSize = { cols: number; rows: number }

export type TerminalController = {
  write(data: Uint8Array): void
  clear(): void
  focus(): void
  fit(): void
  selection(): string
  paste(text: string): void
  dispose(): void
  onData(listener: (data: string) => void): void
  onResize(listener: (size: TerminalSize) => void): void
}

export function createTerminal(container: HTMLElement): TerminalController {
  const term = new Terminal({
    cursorBlink: true,
    fontFamily: 'ui-monospace, SFMono-Regular, Menlo, monospace',
    fontSize: 13,
    theme: { background: '#0b0f14', foreground: '#d6e2f0' },
  })
  const fit = new FitAddon()
  term.loadAddon(fit)
  term.open(container)
  fit.fit()
  const observer = typeof ResizeObserver === 'undefined'
    ? null
    : new ResizeObserver(() => fit.fit())
  observer?.observe(container)
  return {
    write(data) {
      term.write(data)
    },
    clear() {
      term.clear()
    },
    focus() {
      term.focus()
    },
    fit() {
      fit.fit()
    },
    selection() {
      return term.getSelection()
    },
    paste(text) {
      term.paste(text)
    },
    dispose() {
      observer?.disconnect()
      term.dispose()
    },
    onData(listener) {
      term.onData(listener)
    },
    onResize(listener) {
      term.onResize(listener)
    },
  }
}
