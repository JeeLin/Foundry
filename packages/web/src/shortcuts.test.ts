import { describe, expect, it } from 'vitest'
import {
  SHORTCUT_SEQUENCE_TIMEOUT_MS,
  initialShortcutState,
  isTypingTarget,
  nextShortcut,
  type ShortcutState,
} from './shortcuts'

/** Feeds a whole key sequence at exact timestamps and returns the actions. */
function feed(
  keys: Array<[string, number]>,
  authenticating = true,
): { state: ShortcutState, actions: string[] } {
  let state = initialShortcutState()
  const actions: string[] = []
  for (const [key, now] of keys) {
    const step = nextShortcut(state, key, now, authenticating)
    state = step.state
    if (step.action.kind === 'navigate') {
      actions.push(`navigate:${step.action.page}`)
    } else {
      actions.push(step.action.kind)
    }
  }
  return { state, actions }
}

describe('isTypingTarget', () => {
  it('treats form fields and contenteditable as typing, everything else as not', () => {
    for (const tag of ['INPUT', 'TEXTAREA', 'SELECT']) {
      expect(isTypingTarget(document.createElement(tag))).toBe(true)
    }
    const editable = document.createElement('div')
    editable.contentEditable = 'true'
    // jsdom does not derive isContentEditable from contentEditable.
    Object.defineProperty(editable, 'isContentEditable', { value: true })
    expect(isTypingTarget(editable)).toBe(true)
    expect(isTypingTarget(document.createElement('div'))).toBe(false)
    expect(isTypingTarget(null)).toBe(false)
  })
})

describe('nextShortcut', () => {
  it('navigates for each remaining g-prefixed page key', () => {
    // The three destinations own `g c` / `g d` / `g p`.
    const { actions, state } = feed([
      ['g', 100],
      ['c', 150],
      ['g', 200],
      ['d', 250],
      ['g', 300],
      ['p', 350],
    ])
    expect(actions).toEqual([
      'none',
      'navigate:chat',
      'none',
      'navigate:devices',
      'none',
      'navigate:projects',
    ])
    // Every completed sequence forgets the prefix, so `g` never sticks.
    expect(state).toEqual(initialShortcutState())
  })

  it('forgets the prefix after the timeout instead of firing late', () => {
    const inside = feed([['g', 0], ['p', SHORTCUT_SEQUENCE_TIMEOUT_MS - 1]])
    expect(inside.actions).toEqual(['none', 'navigate:projects'])

    const stale = feed([['g', 0], ['p', SHORTCUT_SEQUENCE_TIMEOUT_MS]])
    expect(stale.actions).toEqual(['none', 'none'])
    expect(stale.state).toEqual(initialShortcutState())
  })

  it('drops obsolete and unknown second keys and keeps the state idle', () => {
    const { actions, state } = feed([['g', 0], ['z', 10]])
    expect(actions).toEqual(['none', 'none'])
    expect(state).toEqual(initialShortcutState())
    // Non-page keys must not gain shortcuts by accident.
    for (const key of ['t', 'a', 'j', 's', 'h']) {
      expect(feed([['g', 0], [key, 10]]).actions).toEqual(['none', 'none'])
    }
    // A stray `d` with no prefix must not navigate, otherwise typing anywhere
    // outside an input would jump pages.
    expect(feed([['d', 0]]).actions).toEqual(['none'])
  })

  it('opens help on ? and ignores it before authentication', () => {
    expect(feed([['?', 0]]).actions).toEqual(['help'])
    expect(feed([['?', 0]], false).actions).toEqual(['none'])
    // `g` is inert before authentication too: there are no pages to navigate.
    expect(feed([['g', 0], ['p', 10]], false).actions).toEqual(['none', 'none'])
  })
})
