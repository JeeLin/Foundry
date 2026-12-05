export const DEVICE_STATUS_ONLINE = 'online'
export const DEVICE_STATUS_OFFLINE = 'offline'

/** Device row projection shared by the transport layer and the table view. */
export interface DeviceView {
  node_id: string
  /** Same value as `node_id` on the Hub side; kept for payload fidelity, not rendered. */
  fingerprint: string
  /** User-editable label; empty means the UI falls back to `node_id`. */
  display_name: string
  status: typeof DEVICE_STATUS_ONLINE | typeof DEVICE_STATUS_OFFLINE
  /** Last node-reported version from device metadata; absent until first heartbeat. */
  node_version?: string
  /** Last discrete update stage from device metadata; `idle` is not displayed. */
  update_phase?: string
  last_heartbeat: string
  created_at: string
}
