import { describe, expect, it } from 'vitest'
import { firstGrant, pageRoutes, routeForCommand, validatePassword } from '../src/model'

describe('model', () => {
  it('defines a route label for every view', () => {
    expect(Object.keys(pageRoutes)).toHaveLength(9)
    expect(pageRoutes.workspace).toBe('工作区')
  })

  it('maps commands to views', () => {
    expect(routeForCommand('g w')).toBe('workspace')
    expect(routeForCommand('g s')).toBe('workspace')
    expect(routeForCommand('g p')).toBe('projects')
    expect(routeForCommand('g e')).toBe('environments')
    expect(routeForCommand('g n')).toBe('notifications')
    expect(routeForCommand('x')).toBeNull()
  })

  it('validates passwords', () => {
    expect(validatePassword('short', 'short')).toBe('密码至少 8 位')
    expect(validatePassword('foundry2026', 'other')).toBe('两次密码不一致')
    expect(validatePassword('foundry2026', 'foundry2026')).toBeNull()
  })

  it('reads the first task id from a grant list', () => {
    expect(firstGrant(' #1 , #2 ')).toBe('#1')
    expect(firstGrant('')).toBe('')
    expect(firstGrant(undefined)).toBe('')
  })
})
