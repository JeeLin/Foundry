import { describe, expect, it, vi } from 'vitest'
import { mount } from '@vue/test-utils'
import type { ConversationEvent } from '../api'
import PermissionPanel from './PermissionPanel.vue'

function event(seq: number, kind: string, overrides: Partial<ConversationEvent> = {}): ConversationEvent {
  return {
    seq,
    kind,
    text: '',
    tool_call: null,
    node_id: 'node-a',
    payload_json: '{"tool":"fs.write"}',
    ...overrides,
  }
}

describe('PermissionPanel', () => {
  it('shows the local-answer note and an empty state for no permission events', () => {
    const wrapper = mount(PermissionPanel, { props: { events: [] } })
    expect(wrapper.get('[data-field="permission-panel"]').text()).toContain('本机应答，不经 Hub')
    expect(wrapper.get('[data-state="permissions-empty"]').text()).toBe('暂无权限请求记录')
    expect(wrapper.find('[data-field="permission-events"]').exists()).toBe(false)
  })

  it('defaults to an empty read-only trace when no events are passed', () => {
    const wrapper = mount(PermissionPanel)
    expect(wrapper.get('[data-state="permissions-empty"]').text()).toBe('暂无权限请求记录')
    expect(wrapper.findAll('button')).toHaveLength(0)
  })

  it('filters only permission-kind events case-insensitively', () => {
    const wrapper = mount(PermissionPanel, {
      props: {
        events: [
          event(1, 'user_message'),
          event(2, 'PERMISSION_GRANTED'),
          event(3, 'tool_call'),
          event(4, 'permission_request'),
        ],
      },
    })
    const rows = wrapper.findAll('[data-field="permission-events"] li')
    expect(rows.map((row) => row.attributes('data-seq'))).toEqual(['2', '4'])
    expect(rows.map((row) => row.attributes('data-kind'))).toEqual([
      'PERMISSION_GRANTED',
      'permission_request',
    ])
  })

  it('renders node and payload from the event, or a dash when absent', () => {
    const wrapper = mount(PermissionPanel, {
      props: {
        events: [
          event(2, 'permission_request'),
          event(4, 'permission_granted', { node_id: undefined, payload_json: null }),
        ],
      },
    })
    const rows = wrapper.findAll('[data-field="permission-events"] li')
    expect(rows[0]?.get('[data-field="node"]').text()).toBe('node-a')
    expect(rows[0]?.get('[data-field="payload"]').text()).toBe('{"tool":"fs.write"}')
    expect(rows[1]?.get('[data-field="node"]').text()).toBe('—')
    expect(rows[1]?.get('[data-field="payload"]').text()).toBe('—')
  })

  it('is read-only: no controls and no HTTP call', () => {
    const fetchSpy = vi.fn()
    vi.stubGlobal('fetch', fetchSpy)
    try {
      const wrapper = mount(PermissionPanel, {
        props: { events: [event(2, 'permission_request')] },
      })
      expect(wrapper.findAll('button')).toHaveLength(0)
      expect(wrapper.findAll('form')).toHaveLength(0)
      expect(wrapper.findAll('input')).toHaveLength(0)
      expect(fetchSpy).not.toHaveBeenCalled()
    } finally {
      vi.unstubAllGlobals()
    }
  })
})

describe('PermissionPanel mounted directly from session events', () => {
  it('mounts the permission panel from the selected session events', () => {
    const wrapper = mount(PermissionPanel, {
      props: {
        events: [event(2, 'permission_request')],
      },
    })
    expect(wrapper.get('[data-field="permission-panel"]').text()).toContain('本机应答，不经 Hub')
    expect(wrapper.find('[data-seq="2"]').exists()).toBe(true)
    expect(wrapper.find('[data-seq="1"]').exists()).toBe(false)
  })
})
