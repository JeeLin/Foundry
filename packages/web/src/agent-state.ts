/**
 * Agent states projected from `GET /api/agents`. Unknown values stay explicit:
 * they are presented offline-like rather than silently cast to a known state.
 */
export const AGENT_STATE_MISSING = 'missing'
export const AGENT_STATE_UNAVAILABLE = 'unavailable'
export const AGENT_STATE_READY = 'ready'
export const AGENT_STATE_UNKNOWN = 'unknown'

export type AgentState
  = | typeof AGENT_STATE_MISSING
    | typeof AGENT_STATE_UNAVAILABLE
    | typeof AGENT_STATE_READY
    | typeof AGENT_STATE_UNKNOWN

export interface AgentStatePresentation {
  label: string
  className: `fd-agent-status--${AgentState}`
}

export const AGENT_STATE_PRESENTATION: Readonly<Record<AgentState, AgentStatePresentation>> = {
  [AGENT_STATE_MISSING]: { label: '未找到', className: 'fd-agent-status--missing' },
  [AGENT_STATE_UNAVAILABLE]: { label: '不可用', className: 'fd-agent-status--unavailable' },
  [AGENT_STATE_READY]: { label: '可用', className: 'fd-agent-status--ready' },
  [AGENT_STATE_UNKNOWN]: { label: '未知状态', className: 'fd-agent-status--unknown' },
}

/**
 * Only a `ready` agent can actually run a session. `missing` (not found),
 * `unavailable` (started but unusable) and `unknown` (unrecognized state,
 * presented offline-like) all count as not usable.
 */
export function isAgentUsable(state: AgentState): boolean {
  return state === AGENT_STATE_READY
}

/** True when the list holds at least one agent a session can be created on. */
export function hasUsableAgent(agents: readonly { state: AgentState }[]): boolean {
  return agents.some((agent) => isAgentUsable(agent.state))
}

/** Alert shown when every known agent is unusable (see `hasUsableAgent`). */
export const NO_USABLE_AGENT_MESSAGE = '当前设备无可用 agent'
