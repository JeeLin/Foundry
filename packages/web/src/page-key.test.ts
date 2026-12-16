import { describe, expect, it } from 'vitest'
import {
  chatHash,
  pageFromHash,
  pageHash,
  projectHash,
  projectIdFromHash,
  sessionIdFromHash,
} from './page-key'

describe('pageFromHash', () => {
  it('recognises canonical hashes and normalises a trailing slash', () => {
    expect(pageHash('chat')).toBe('#/chat')
    expect(pageHash('devices')).toBe('#/devices')
    expect(pageHash('projects')).toBe('#/projects')
    expect(pageFromHash('#/chat')).toBe('chat')
    expect(pageFromHash('#/devices')).toBe('devices')
    expect(pageFromHash('#/projects')).toBe('projects')
    expect(pageFromHash('#/projects/')).toBe('projects')
  })

  it('resolves deep-link hashes to their page', () => {
    expect(pageFromHash('#/chat/s1')).toBe('chat')
    expect(pageFromHash('#/chat/s1/')).toBe('chat')
    expect(pageFromHash('#/projects/p1')).toBe('projects')
  })

  it('keeps legacy destinations alive instead of landing on a dead page', () => {
    expect(pageFromHash('#/home')).toBe('chat')
    expect(pageFromHash('#/settings')).toBe('chat')
    expect(pageFromHash('#/project')).toBe('projects')
  })

  it('falls back to the chat page for missing and malformed hashes', () => {
    expect(pageFromHash(undefined)).toBe('chat')
    expect(pageFromHash(null)).toBe('chat')
    expect(pageFromHash('')).toBe('chat')
    expect(pageFromHash('#/unknown')).toBe('chat')
    expect(pageFromHash('#chat')).toBe('chat')
  })
})

describe('deep-link hashes', () => {
  it('round-trips a session id through chatHash', () => {
    expect(chatHash('s1')).toBe('#/chat/s1')
    expect(sessionIdFromHash('#/chat/s1')).toBe('s1')
    expect(sessionIdFromHash('#/chat/s1/')).toBe('s1')
    expect(sessionIdFromHash(chatHash('a b/c'))).toBe('a b/c')
  })

  it('round-trips a project id through projectHash', () => {
    expect(projectHash('p1')).toBe('#/projects/p1')
    expect(projectIdFromHash('#/projects/p1')).toBe('p1')
    expect(projectIdFromHash(projectHash('a b'))).toBe('a b')
  })

  it('returns undefined when the hash names no deep link', () => {
    expect(sessionIdFromHash('#/chat')).toBeUndefined()
    expect(sessionIdFromHash('#/devices')).toBeUndefined()
    expect(sessionIdFromHash(undefined)).toBeUndefined()
    expect(sessionIdFromHash(null)).toBeUndefined()
    expect(projectIdFromHash('#/projects')).toBeUndefined()
    expect(projectIdFromHash('#/chat/s1')).toBeUndefined()
    expect(projectIdFromHash(null)).toBeUndefined()
  })

  it('keeps an undecodable segment raw instead of dropping it', () => {
    expect(sessionIdFromHash('#/chat/%E0%A4%A')).toBe('%E0%A4%A')
    expect(projectIdFromHash('#/projects/%E0%A4%A')).toBe('%E0%A4%A')
  })
})
