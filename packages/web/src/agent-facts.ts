import { AGENT_STATE_PRESENTATION } from './agent-state'
import type { AgentView } from './api'

/**
 * The display shape of an agent row/detail. Both AgentDetail and AgentTable
 * render these facts, so formatting lives here once: changing a placeholder or
 * a state label here changes both views instead of leaving one to drift.
 */
export interface AgentFacts {
  stateLabel: string
  stateClass: string
  detectedBin: string
  origin: string
  capabilities: string
  note: string
  scannedAt: string
}

export function agentFacts(agent: AgentView): AgentFacts {
  const presentation = AGENT_STATE_PRESENTATION[agent.state]
  return {
    stateLabel: presentation.label,
    stateClass: presentation.className,
    detectedBin: agent.detected_bin ?? '—',
    origin: agent.is_custom ? '手填 bin' : '自动扫描',
    capabilities: agent.capabilities.length === 0 ? '—' : agent.capabilities.join('、'),
    note: agent.note ?? '—',
    scannedAt: agent.scanned_at,
  }
}
