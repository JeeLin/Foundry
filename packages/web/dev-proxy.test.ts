import type { IncomingMessage } from 'node:http'
import { describe, expect, it } from 'vitest'
import {
  devProxy,
  HUB_HTTP,
  HUB_WS,
  pagesStayLocal,
} from './dev-proxy.config'

function request(method: string, url = '/login'): IncomingMessage {
  return { method, url } as IncomingMessage
}

function bypassFor(route: string) {
  const entry = devProxy[route]
  if (!entry || typeof entry === 'string' || !entry.bypass) {
    throw new Error(`${route} must be a proxy options object with bypass`)
  }
  return entry.bypass
}

describe('devProxy', () => {
  it('forwards /api and /healthz to the Hub over HTTP', () => {
    expect(devProxy['/api']).toBe(HUB_HTTP)
    expect(devProxy['/healthz']).toBe(HUB_HTTP)
    expect(HUB_HTTP).toBe('http://127.0.0.1:8080')
  })

  it('forwards /ws to the Hub over WebSocket', () => {
    expect(devProxy['/ws']).toEqual({ target: HUB_WS, ws: true })
    expect(HUB_WS).toBe('ws://127.0.0.1:8080')
  })

  it.each(['/login', '/setup'])(
    'keeps GET and HEAD on Vite but forwards other methods for %s',
    (route) => {
      const bypass = bypassFor(route)
      // A string makes Vite call next() (SPA shell); undefined = forward to Hub
      const url = `${route}?from=vite`
      expect(bypass(request('GET', url), {} as never, {} as never)).toBe(url)
      expect(bypass(request('HEAD', url), {} as never, {} as never)).toBe(url)
      expect(bypass(request('POST', url), {} as never, {} as never)).toBeUndefined()
      expect(bypass(request('PUT', url), {} as never, {} as never)).toBeUndefined()
    },
  )

  it('uses the shared pagesStayLocal predicate for both page routes', () => {
    expect(bypassFor('/login')).toBe(pagesStayLocal)
    expect(bypassFor('/setup')).toBe(pagesStayLocal)
  })
})
