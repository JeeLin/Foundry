import { describe, expect, it } from 'vitest'
import { DEV_HUB_BIND, parseDevHubBind } from './dev-hub.config'

describe('dev hub bind', () => {
  it('keeps the shared loopback bind', () => {
    expect(DEV_HUB_BIND).toBe('127.0.0.1:8080')
    expect(parseDevHubBind('127.0.0.1:8080')).toEqual({ host: '127.0.0.1', port: 8080 })
  })

  it.each([
    '',
    '127.0.0.1',
    '127.0.0.1:',
    ':8080',
    '127.0.0.1:8080:extra',
    '127.0.0.1:abc',
    '127.0.0.1:0',
    '127.0.0.1:-1',
    '127.0.0.1:65536',
    '127.0.0.1:1.5',
  ])('rejects invalid bind %j', (bind) => {
    expect(() => parseDevHubBind(bind)).toThrow('invalid DEV_HUB_BIND')
  })
})
