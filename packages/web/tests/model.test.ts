import { describe, expect, it } from 'vitest'
import { guideOrder, isSupportedView, pageRoutes, railOrder, routeForCommand, validatePassword } from '../src/model'

describe('model', () => {
  it('defines rail and guide order', () => {
    expect(railOrder).toEqual(['environments', 'projects', 'sessions'])
    expect(guideOrder).toEqual(['创建环境', '创建项目', '接入节点', '进入工作区'])
  })

  it('validates supported views', () => {
    expect(isSupportedView('workspace')).toBe(true)
    expect(isSupportedView('missing')).toBe(false)
    expect(Object.keys(pageRoutes)).toHaveLength(9)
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
})
