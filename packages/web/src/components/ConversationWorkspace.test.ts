import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import ConversationWorkspace from './ConversationWorkspace.vue'
import ToolCallCard from './ToolCallCard.vue'
import {
  TOOL_CALL_COMPLETED,
  TOOL_CALL_FAILED,
  type ConversationEvent,
  type ToolCallState,
} from '../api'

const toolEvent = (seq: number, state: ToolCallState = TOOL_CALL_COMPLETED): ConversationEvent => ({
  seq,
  kind: 'tool_call',
  text: '',
  tool_call: {
    tool_call_id: `call-${seq}`,
    title: 'read_file',
    input: '{"path":"a.txt"}',
    output: 'hello',
    state,
    fd_started_at: 1_000,
    fd_finished_at: 1_500,
  },
})

type WorkspaceProps = {
  sessionId?: string
  sessionLabel?: string
  events: ConversationEvent[]
  loading: boolean
  error?: string
  sendable?: boolean
}

function mountWorkspace(props: Partial<WorkspaceProps> = {}): ReturnType<typeof mount> {
  return mount(ConversationWorkspace, {
    props: { events: [], loading: false, ...props } as WorkspaceProps,
  })
}

describe('ConversationWorkspace', () => {
  it('guides to the device overview and hides the composer without a session', () => {
    const wrapper = mountWorkspace()
    expect(wrapper.get('[data-state="no-session"]').text()).toContain('还没有会话')
    expect(wrapper.find('.fd-conversation__composer').exists()).toBe(false)
    expect(wrapper.find('.fd-conversation__stream').exists()).toBe(false)
    expect(wrapper.get('.fd-state-line').text()).toBe('还没有选择会话')
  })

  it('asks the shell to open the device overview', async () => {
    const wrapper = mountWorkspace()
    await wrapper.get('[data-state="no-session"] button').trigger('click')
    expect(wrapper.emitted('browse-agents')).toHaveLength(1)
  })

  it('shows the session label when a session is open', () => {
    const wrapper = mountWorkspace({
      sessionId: 'sess-1',
      sessionLabel: 'dsh @ mac-mini',
      events: [],
      loading: true,
    })
    expect(wrapper.get('[data-field="session-label"]').text()).toBe('dsh @ mac-mini')
    expect(wrapper.get('[data-state="loading"]').text()).toBe('正在读取事件…')
    // Loading never shows the empty guide: the two states are exclusive.
    expect(wrapper.find('[data-state="empty-events"]').exists()).toBe(false)
  })

  it('falls back to the raw session id when no label is given', () => {
    const wrapper = mountWorkspace({ sessionId: 'sess-1', events: [], loading: false })
    expect(wrapper.get('[data-field="session-label"]').text()).toBe('sess-1')
  })

  it('renders the error with a retry that re-requests the history', async () => {
    const wrapper = mountWorkspace({
      sessionId: 'sess-1',
      events: [],
      loading: false,
      error: '读取事件失败：HTTP 500',
    })
    expect(wrapper.get('.fd-error').text()).toBe('读取事件失败：HTTP 500')
    await wrapper.get('.fd-error-block button').trigger('click')
    // 带上 sessionId：父层不该去猜「刚失败的是哪一个会话」。
    expect(wrapper.emitted('retry')).toEqual([['sess-1']])
  })

  it('shows the empty-events guide for a session with no events', () => {
    const wrapper = mountWorkspace({ sessionId: 'sess-1', events: [], loading: false })
    expect(wrapper.get('[data-state="empty-events"]').text()).toContain('这个会话还没有事件')
  })

  it('renders tool calls, message text and never drops an unknown kind', () => {
    const wrapper = mountWorkspace({
      sessionId: 'sess-1',
      loading: false,
      events: [
        { seq: 1, kind: 'user_message', text: '看一下 a.txt', tool_call: null },
        toolEvent(2),
        { seq: 3, kind: 'agent_message', text: '内容是 hello', tool_call: null },
        { seq: 4, kind: 'plan', text: '内部思考', tool_call: null },
      ],
    })
    const events = wrapper.findAll('.fd-conversation__event')
    expect(events).toHaveLength(4)
    expect(events[0]!.get('.fd-conversation__text').text()).toBe('看一下 a.txt')
    // The tool call is aggregated into one card, with the five elements intact.
    expect(events[1]!.findComponent(ToolCallCard).exists()).toBe(true)
    expect(events[1]!.get('[data-field="duration"]').text()).toBe('500ms')
    expect(events[2]!.get('.fd-conversation__text').text()).toBe('内容是 hello')
    expect(events[3]!.get('.fd-conversation__unknown').text()).toBe('未渲染事件（plan）')
    expect(events[3]!.attributes('data-kind')).toBe('plan')
  })

  it('keeps the composer disabled until there is text to send', async () => {
    const wrapper = mountWorkspace({ sessionId: 'sess-1', events: [], loading: false, sendable: true })
    const button = wrapper.get('button[type="submit"]')
    // Empty input is the only reason it is disabled; it is not pre-disabled.
    expect(button.attributes('disabled')).toBeDefined()

    await wrapper.get('#fd-conversation-input').setValue('你好')
    expect(button.attributes('disabled')).toBeUndefined()

    await wrapper.get('#fd-conversation-input').setValue('   ')
    expect(button.attributes('disabled')).toBeDefined()
  })

  it('keeps the draft until the parent acknowledges with a new event', async () => {
    const wrapper = mount(ConversationWorkspace, {
      props: { sessionId: 'sess-1', events: [], loading: false, sendable: true },
    })
    const input = wrapper.get('#fd-conversation-input')
    await input.setValue('要保住的内容')
    await input.trigger('keydown', { key: 'Enter' })

    expect(wrapper.emitted('send')).toEqual([['要保住的内容']])
    // Nothing came back yet: the text is still there, so a failed send loses nothing.
    expect((input.element as HTMLTextAreaElement).value).toBe('要保住的内容')

    await wrapper.setProps({
      events: [{ seq: 1, kind: 'user_message', text: '要保住的内容', tool_call: null }],
    })
    expect((input.element as HTMLTextAreaElement).value).toBe('')

    // A second message in the same session clears it again, so a follow-up
    // never has to be typed twice.
    await input.setValue('第二条')
    await wrapper.setProps({
      events: [
        { seq: 1, kind: 'agent_message', text: '好', tool_call: null },
        { seq: 2, kind: 'agent_message', text: '再一条', tool_call: null },
      ],
    })
    expect((input.element as HTMLTextAreaElement).value).toBe('')
  })

  it('sends with Enter, inserts a newline with Shift+Enter and keeps the draft on failure', async () => {
    const wrapper = mountWorkspace({ sessionId: 'sess-1', events: [], loading: false, sendable: true })
    const input = wrapper.get('#fd-conversation-input')

    await input.setValue('第一行')
    await input.trigger('keydown', { key: 'Enter', shiftKey: true })
    expect(wrapper.emitted('send')).toBeUndefined()
    expect((input.element as HTMLTextAreaElement).value).toBe('第一行')

    await input.trigger('keydown', { key: 'Enter' })
    expect(wrapper.emitted('send')).toEqual([['第一行']])
    // Clearing waits for the acknowledged event, not for the keystroke.
    expect((input.element as HTMLTextAreaElement).value).toBe('第一行')

    // A composing keystroke belongs to the IME, not to us.
    await input.setValue('にほんご')
    await input.trigger('keydown', { key: 'Enter', isComposing: true })
    expect(wrapper.emitted('send')).toHaveLength(1)
    expect((input.element as HTMLTextAreaElement).value).toBe('にほんご')
  })

  it('submits the form as well, and refuses an empty draft', async () => {
    const wrapper = mountWorkspace({ sessionId: 'sess-1', events: [], loading: false, sendable: true })
    await wrapper.get('form').trigger('submit')
    expect(wrapper.emitted('send')).toBeUndefined()

    await wrapper.get('#fd-conversation-input').setValue('从表单发送')
    await wrapper.get('form').trigger('submit')
    expect(wrapper.emitted('send')).toEqual([['从表单发送']])
  })

  it('tells the user sending is not open yet instead of faking a transport', () => {
    const wrapper = mountWorkspace({ sessionId: 'sess-1', events: [], loading: false })
    expect(wrapper.get('.fd-conversation__actions .fd-state-line').text()).toBe(
      '会话发送将在后续里程碑开放',
    )
    expect(wrapper.get('button[type="submit"]').attributes('disabled')).toBeDefined()
  })

  it('renders a failed tool call as failed, not as a plain message', () => {
    const wrapper = mountWorkspace({
      sessionId: 'sess-1',
      loading: false,
      events: [toolEvent(1, TOOL_CALL_FAILED)],
    })
    expect(wrapper.get('.fd-toolcall__outcome').text()).toBe('失败')
    expect(wrapper.get('.fd-toolcall').attributes('data-state')).toBe(TOOL_CALL_FAILED)
  })
})
