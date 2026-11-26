import devHubConfig from './dev-hub.config.json'

export interface DevHubBind {
  host: string
  port: number
}

export function parseDevHubBind(bind: string): DevHubBind {
  const [host, port, ...rest] = bind.split(':')
  if (!host || !port || rest.length > 0) {
    throw new Error(`invalid DEV_HUB_BIND: ${bind}`)
  }
  return { host, port: Number(port) }
}

export const DEV_HUB_BIND = devHubConfig.AFHUB_BIND

const parsed = parseDevHubBind(DEV_HUB_BIND)
export const DEV_HUB_HOST = parsed.host
export const DEV_HUB_PORT = parsed.port

export const HUB_HTTP = `http://${DEV_HUB_BIND}`
export const HUB_WS = `ws://${DEV_HUB_BIND}`
