export const DEVICE_STATUS_ONLINE = 'online'
export const DEVICE_STATUS_OFFLINE = 'offline'

/** Device row projection shared by the transport layer and the table view. */
export interface DeviceView {
  node_id: string
  /** Same value as `node_id` on the Hub side; kept for payload fidelity, not rendered. */
  fingerprint: string
  status: typeof DEVICE_STATUS_ONLINE | typeof DEVICE_STATUS_OFFLINE
  last_heartbeat: string
  created_at: string
}
