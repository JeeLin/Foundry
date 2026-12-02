import type { AgentView } from './api'
import { AGENT_STATE_READY } from './agent-state'

/** One deterministic agent view for component tests; callers override only what matters. */
export function agentFixture(overrides: Partial<AgentView> = {}): AgentView {
  return {
    scan_id: 'scan-1',
    node_id: 'node-a',
    agent_id: 'dsh',
    state: AGENT_STATE_READY,
    capabilities: ['session/list', 'session/resume'],
    note: null,
    detected_bin: '/usr/local/bin/dsh',
    is_custom: false,
    scanned_at: '2026-12-02 10:00:00',
    ...overrides,
  }
}
