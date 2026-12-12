import { describe, expect, it } from 'vitest'
import { pageFromHash, pageHash } from './page-key'

describe('pageFromHash', () => {
  it('recognises canonical hashes and normalises a trailing slash', () => {
    expect(pageHash('home')).toBe('#/home')
    expect(pageHash('project')).toBe('#/project')
    expect(pageHash('settings')).toBe('#/settings')
    expect(pageFromHash('#/home')).toBe('home')
    expect(pageFromHash('#/project')).toBe('project')
    expect(pageFromHash('#/settings')).toBe('settings')
    expect(pageFromHash('#/settings/')).toBe('settings')
  })

  it('falls back to the home page for missing and malformed hashes', () => {
    expect(pageFromHash(undefined)).toBe('home')
    expect(pageFromHash(null)).toBe('home')
    expect(pageFromHash('')).toBe('home')
    expect(pageFromHash('#/unknown')).toBe('home')
    expect(pageFromHash('#settings')).toBe('home')
  })
})
