import type { ProxyOptions } from 'vite'

export const HUB_HTTP = 'http://127.0.0.1:8080'
export const HUB_WS = 'ws://127.0.0.1:8080'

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
