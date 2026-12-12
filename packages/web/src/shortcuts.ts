import { PAGE_SHORTCUTS, type PageKey } from './page-key'

/** How long a leading `g` waits for its scene key before it is forgotten. */
export const SHORTCUT_SEQUENCE_TIMEOUT_MS = 1000

export interface ShortcutState {
  /** True while a leading `g` is waiting for its scene key. */
  pending: boolean
  /** Set when the sequence starts or stops waiting; callers schedule the reset. */
  startedAt: number
}

export type ShortcutAction
  = | { kind: 'navigate', page: PageKey }
    | { kind: 'help' }
    | { kind: 'none' }

const editableTags = new Set(['INPUT', 'TEXTAREA', 'SELECT'])

/**
 * A `g <key>` sequence only makes sense where the user is not typing: a bare
 * `d` typed into a password field must reach the field, not trigger navigation.
 */
export function isTypingTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) {
    return false
  }
  if (editableTags.has(target.tagName)) {
    return true
  }
  return target.isContentEditable
}

export function initialShortcutState(): ShortcutState {
  return { pending: false, startedAt: 0 }
}

/**
 * Pure key-sequence state machine: no timers, no DOM writes. The caller owns
 * the clock and feeds it in, so the timeout rule is testable without faking
 * timers and the component stays free of scheduling logic.
 */
export function nextShortcut(
  state: ShortcutState,
  key: string,
  now: number,
  authenticating: boolean,
): { state: ShortcutState, action: ShortcutAction } {
  const expired = state.pending && now - state.startedAt >= SHORTCUT_SEQUENCE_TIMEOUT_MS
  const current = expired ? initialShortcutState() : state

  if (key === '?') {
    if (!authenticating) {
      return { state: initialShortcutState(), action: { kind: 'none' } }
    }
    return { state: initialShortcutState(), action: { kind: 'help' } }
  }

  if (current.pending) {
    const page = PAGE_SHORTCUTS[key]
    if (page === undefined) {
      return { state: initialShortcutState(), action: { kind: 'none' } }
    }
    return { state: initialShortcutState(), action: { kind: 'navigate', page } }
  }

  if (key === 'g' && authenticating) {
    return { state: { pending: true, startedAt: now }, action: { kind: 'none' } }
  }

  return { state: initialShortcutState(), action: { kind: 'none' } }
}
