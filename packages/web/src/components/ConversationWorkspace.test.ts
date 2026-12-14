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
  draft?: string
  sendError?: string
}

function mountWorkspace(props: Partial<WorkspaceProps> = {}): ReturnType<typeof mount> {
  return mount(ConversationWorkspace, {
    props: { events: [], loading: false, ...props } as WorkspaceProps,
  })
}

const openSessionProps: WorkspaceProps = {
  sessionId: 'sess-1',
  events: [],
  loading: false,
}

describe('ConversationWorkspace', () => {
  it('guides to the device overview and hides the composer without a session', () => {
    const wrapper = mountWorkspace()
    const empty = wrapper.get('[data-state="no-session"]')
    expect(empty.text()).toContain('还没有会话')
    expect(empty.get('.fd-blank__body').text()).toBe('去设备概览接入 agent 后即可新建会话，并开始对话。')
    expect(empty.text()).not.toContain('回到这里')
    expect(wrapper.find('.fd-blank__steps').exists()).toBe(false)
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
        { seq: 5, kind: 'error', text: '上游连接已断开（transport）', tool_call: null },
        { seq: 6, kind: 'mystery', text: '', tool_call: null },
        { seq: 7, kind: 'error', text: '', tool_call: null },
      ],
    })
    const events = wrapper.findAll('.fd-conversation__event')
    expect(events).toHaveLength(7)
    expect(events[0]!.get('.fd-conversation__text').text()).toBe('看一下 a.txt')
    // The tool call is aggregated into one card, with the five elements intact.
    expect(events[1]!.findComponent(ToolCallCard).exists()).toBe(true)
    expect(events[1]!.get('[data-field="duration"]').text()).toBe('500ms')
    expect(events[2]!.get('.fd-conversation__text').text()).toBe('内容是 hello')
    // Unknown kinds keep their raw text; the kind alone must never hide it.
    expect(events[3]!.get('.fd-conversation__unknown').text()).toBe('内部思考')
    expect(events[3]!.attributes('data-kind')).toBe('plan')
    // An error event renders its reason in error styling, never as a bare kind.
    expect(events[4]!.get('.fd-conversation__error').text()).toBe('上游连接已断开（transport）')
    expect(events[4]!.attributes('data-kind')).toBe('error')
    // An unknown kind with no text falls back to naming the kind.
    expect(events[5]!.get('.fd-conversation__unknown').text()).toBe('未渲染事件（mystery）')
    // An error with no text falls back the same way, in error styling.
    expect(events[6]!.get('.fd-conversation__error').text()).toBe('未渲染事件（error）')
    expect(events[6]!.attributes('data-kind')).toBe('error')
  })

  it('keeps the composer disabled and hinted when the session cannot send', () => {
    const wrapper = mountWorkspace(openSessionProps)
    const composer = wrapper.get('[data-field="composer"]')
    expect(composer.get('[data-field="draft"]').attributes()).toHaveProperty('disabled', '')
    expect(composer.get('[data-field="draft"]').attributes('placeholder')).toBe(
      '输入消息，Enter 发送，Shift+Enter 换行',
    )
    expect(composer.get('.fd-state-line').text()).toBe('请先选择一个会话')
    expect(composer.get('[data-action="send"]').attributes()).toHaveProperty('disabled', '')
    expect(composer.get('[data-action="cancel"]').attributes()).toHaveProperty('disabled', '')
  })

  it('enables the send surface only for a live session with a non-empty draft', async () => {
    const wrapper = mountWorkspace({ ...openSessionProps, sendable: true })
    const input = wrapper.get('[data-field="draft"]')
    const send = wrapper.get('[data-action="send"]')
    expect(input.attributes()).not.toHaveProperty('disabled')
    expect(send.attributes()).toHaveProperty('disabled', '')
    expect(wrapper.find('.fd-state-line').exists()).toBe(false)

    await input.setValue('   ')
    expect(send.attributes()).toHaveProperty('disabled', '')

    await input.setValue('  看一下 a.txt  ')
    // `setValue` only emits input; the draft prop is owned by the shell. Passing
    // it back is what enables the button, so assert both halves of the contract.
    expect(wrapper.emitted('update:draft')?.at(-1)).toEqual(['  看一下 a.txt  '])
    await wrapper.setProps({ draft: '  看一下 a.txt  ' })
    expect(send.attributes()).not.toHaveProperty('disabled')
    expect(wrapper.get('[data-action="cancel"]').attributes()).not.toHaveProperty('disabled')
  })

  it('sends by Enter and keeps Shift+Enter as a newline', async () => {
    const wrapper = mountWorkspace({ ...openSessionProps, sendable: true, draft: '第一行' })
    const input = wrapper.get('[data-field="draft"]')
    await input.trigger('keydown', { key: 'Enter', shiftKey: true })
    expect(wrapper.emitted('send')).toBeUndefined()

    await input.trigger('keydown', { key: 'Enter' })
    expect(wrapper.emitted('send')).toEqual([['第一行']])
  })

  it('does not send while an IME composition is in progress', async () => {
    const wrapper = mountWorkspace({ ...openSessionProps, sendable: true, draft: '中文' })
    const input = wrapper.get('[data-field="draft"]')
    await input.trigger('compositionstart')
    await input.trigger('keydown', { key: 'Enter' })
    expect(wrapper.emitted('send')).toBeUndefined()

    await input.trigger('compositionend')
    await input.trigger('keydown', { key: 'Enter' })
    expect(wrapper.emitted('send')).toEqual([['中文']])
  })

  it('submits the form with the current draft and emits cancel', async () => {
    const wrapper = mountWorkspace({
      ...openSessionProps,
      sendable: true,
      draft: '请继续',
    })
    await wrapper.get('[data-field="composer"]').trigger('submit')
    expect(wrapper.emitted('send')).toEqual([['请继续']])
    await wrapper.get('[data-action="cancel"]').trigger('click')
    expect(wrapper.emitted('cancel')).toHaveLength(1)
  })

  it('does not submit an empty or non-sendable draft', async () => {
    const wrapper = mountWorkspace({ ...openSessionProps, draft: '   ' })
    await wrapper.get('[data-field="composer"]').trigger('submit')
    await wrapper.get('[data-field="draft"]').trigger('keydown', { key: 'Enter' })
    expect(wrapper.emitted('send')).toBeUndefined()
  })

  it('shows a readable send error while keeping the draft visible', () => {
    const wrapper = mountWorkspace({
      ...openSessionProps,
      sendable: true,
      draft: '重试这段',
      sendError: '发送失败：连接中断',
    })
    expect(wrapper.get('[data-field="send-error"]').text()).toBe('发送失败：连接中断')
    expect(wrapper.get('[data-field="draft"]').element).toHaveProperty('value', '重试这段')
  })

  it('emits promote from the session header action', async () => {
    const wrapper = mountWorkspace(openSessionProps)
    expect(wrapper.get('[data-action="promote-session"]').text()).toBe('转为任务')
    await wrapper.get('[data-action="promote-session"]').trigger('click')
    expect(wrapper.emitted('promote')).toHaveLength(1)
  })

  it('hides the promote action without a session', () => {
    const wrapper = mountWorkspace()
    expect(wrapper.find('[data-action="promote-session"]').exists()).toBe(false)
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
