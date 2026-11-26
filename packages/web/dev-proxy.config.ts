import type { ProxyOptions } from 'vite'
import { HUB_HTTP, HUB_WS } from './dev-hub.config'

export { HUB_HTTP, HUB_WS } from './dev-hub.config'

type Bypass = NonNullable<ProxyOptions['bypass']>

/**
 * Page routes keep GET/HEAD in Vite so dev HMR and the SPA shell work;
 * every other method (login/setup submissions) is forwarded to the Hub.
 */
export const pagesStayLocal: Bypass = (req) => {
  const method = req?.method?.toUpperCase()
  // A string makes Vite call next() (SPA shell); undefined forwards to the Hub.
  return method === 'GET' || method === 'HEAD' ? req.url : undefined
}

export const devProxy: Record<string, string | ProxyOptions> = {
  '/api': HUB_HTTP,
  '/healthz': HUB_HTTP,
  '/ws': { target: HUB_WS, ws: true },
  '/login': { target: HUB_HTTP, bypass: pagesStayLocal },
  '/setup': { target: HUB_HTTP, bypass: pagesStayLocal },
}
