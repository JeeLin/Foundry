import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { firstGrant, formatSessionClock, pageRoutes, routeForCommand, taskStatuses, TASK_DECISION_APPROVE, TASK_DECISION_REJECT, validatePassword } from '../src/model'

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

describe('shared vocabulary', () => {
  // happy-dom has no file URLs, so the repo root is the test runner's cwd.
  const statusSource = readFileSync('../../apps/hub/src/status.rs', 'utf8')
  const statusValue = (name: string): string => {
    const match = statusSource.match(new RegExp(`pub const ${name}: &str = "([^"]+)";`))
    expect(match, `${name} is missing from apps/hub/src/status.rs`).not.toBeNull()
    return match![1]
  }

  it('keeps the task board statuses identical to the Hub', () => {
    // The board filters and the Hub counts compare these strings, so a rename
    // on one side must fail here instead of silently emptying a column.
    expect([...taskStatuses]).toEqual([
      statusValue('TASK_TODO'),
      statusValue('TASK_RUNNING'),
      statusValue('TASK_PENDING_DECISION'),
      statusValue('TASK_PENDING_ACCEPTANCE'),
      statusValue('TASK_FAILED'),
      statusValue('TASK_DONE'),
    ])
  })

  it('keeps the task decisions identical to the Hub', () => {
    expect(TASK_DECISION_APPROVE).toBe(statusValue('TASK_DECISION_APPROVE'))
    expect(TASK_DECISION_REJECT).toBe(statusValue('TASK_DECISION_REJECT'))
  })

  it('shortens the session time to a clock, then 昨天', () => {
    const day = 24 * 60 * 60 * 1000
    const now = new Date(2026, 11, 24, 15, 30).getTime()
    expect(formatSessionClock(Math.floor(now / 1000), now)).toBe('15:30')
    expect(formatSessionClock(Math.floor((now - day) / 1000), now)).toBe('昨天')
    expect(formatSessionClock(Math.floor((now - 3 * day) / 1000), now)).toBe('15:30')
    // A session older than 99 days is far past any real case but must not
    // throw or return an empty label.
    // The clock is shown in the viewer's local time, so the expectation is local too.
    const epoch = new Date(0)
    const epochClock = `${String(epoch.getHours()).padStart(2, '0')}:${String(epoch.getMinutes()).padStart(2, '0')}`
    expect(formatSessionClock(0, now)).toBe(epochClock)
  })
})
