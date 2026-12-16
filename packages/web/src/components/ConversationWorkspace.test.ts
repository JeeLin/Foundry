import { describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import ConversationWorkspace from './ConversationWorkspace.vue'
import ToolCallCard from './ToolCallCard.vue'
import {
  TOOL_CALL_COMPLETED,
  TOOL_CALL_FAILED,
  type ConversationEvent,
  type ToolCallState,
} from '../api'
import { NO_USABLE_AGENT_MESSAGE } from '../agent-state'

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
  sessionFullLabel?: string
  events: ConversationEvent[]
  loading: boolean
  error?: string
  sendable?: boolean
  draft?: string
  sendError?: string
  noUsableAgent?: boolean
  rescanNodeId?: string
  sessionMeta?: {
    sessionId: string
    agentId: string
    nodeId: string
    createdAt: number
    updatedAt: number
    durationLabel: string
    stateLabel: string
  }
  sessionCwd?: string
  sessionModel?: string
  imageCapable?: boolean
  changedFiles?: string[]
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
  it('keeps the prototype three-column workspace with a persistent composer when no session is selected', () => {
    const wrapper = mountWorkspace()
    const empty = wrapper.get('[data-state="no-session"]')
    expect(empty.text()).toContain('还没有会话')
    expect(empty.classes()).toContain('fd-conversation__empty-workspace')
    expect(wrapper.find('.fd-blank').exists()).toBe(false)
    expect(empty.text()).not.toContain('回到这里')
    expect(wrapper.find('.fd-conversation__composer').exists()).toBe(true)
    expect(wrapper.find('.fd-conversation__stream').exists()).toBe(false)
    expect(wrapper.get('.fd-state-line').text()).toBe('请先选择一个会话')
  })

  it('asks the shell to open the device overview', async () => {
    const wrapper = mountWorkspace()
    await wrapper.get('[data-empty-browse]').trigger('click')
    expect(wrapper.emitted('browse-agents')).toHaveLength(1)
  })

  it('asks the shell to open the new-session panel from the compact guide', async () => {
    const wrapper = mountWorkspace()
    await wrapper.get('[data-action="new-session"]').trigger('click')
    expect(wrapper.emitted('new-session')).toHaveLength(1)
  })

  it('blocks the empty guide and offers a rescan when no agent is usable', async () => {
    const wrapper = mountWorkspace({
      noUsableAgent: true,
      rescanNodeId: 'mac-mini',
    })
    const empty = wrapper.get('[data-state="no-session"]')
    expect(empty.get('[data-field="no-usable-agent"]').text()).toBe(NO_USABLE_AGENT_MESSAGE)
    expect(empty.get('[data-empty-browse]').attributes()).toHaveProperty('disabled', '')
    expect(empty.get('[data-action="new-session"]').attributes()).toHaveProperty('disabled', '')
    await empty.get('[data-action="rescan-agent"]').trigger('click')
    expect(wrapper.emitted('rescan-agent')).toEqual([['mac-mini']])
  })

  it('emits nothing when requestRescan runs with a blank node id', () => {
    // The template hides the rescan button when rescanNodeId is falsy, so
    // the blank-id guard in requestRescan is only reachable by invoking
    // the handler directly with the prop blanked.
    const wrapper = mountWorkspace({
      noUsableAgent: true,
      rescanNodeId: '',
    })
    const vm = wrapper.vm as unknown as { requestRescan(): void }
    vm.requestRescan()
    expect(wrapper.emitted('rescan-agent') ?? []).toEqual([])
  })

  it('keeps the empty guide enabled when a usable agent exists', () => {
    const wrapper = mountWorkspace({
      noUsableAgent: false,
      rescanNodeId: 'mac-mini',
    })
    const empty = wrapper.get('[data-state="no-session"]')
    expect(empty.find('[data-field="no-usable-agent"]').exists()).toBe(false)
    expect(empty.get('[data-empty-browse]').attributes()).not.toHaveProperty('disabled')
    expect(empty.get('[data-action="new-session"]').attributes()).not.toHaveProperty('disabled')
    expect(empty.find('[data-action="rescan-agent"]').exists()).toBe(false)
  })

  it('does not block the empty guide while the usable-agent state is unknown', () => {
    for (const props of [{}, { noUsableAgent: false }] as Partial<WorkspaceProps>[]) {
      const wrapper = mountWorkspace(props)
      const empty = wrapper.get('[data-state="no-session"]')
      expect(empty.find('[data-field="no-usable-agent"]').exists()).toBe(false)
      expect(empty.get('[data-empty-browse]').attributes()).not.toHaveProperty('disabled')
      wrapper.unmount()
    }
  })

  it('shows the session label when a session is open', () => {
    const wrapper = mountWorkspace({
      sessionId: 'sess-1',
      sessionLabel: 'dsh @ mac-mini',
      events: [],
      loading: true,
    })
    expect(wrapper.get('[data-field="session-label"]').text()).toBe('dsh @ mac-mini')
    expect(wrapper.get('[data-field="session-label"]').attributes()).not.toHaveProperty('title')
    expect(wrapper.get('[data-state="loading"]').text()).toBe('正在读取事件…')
    // Loading never shows the empty guide: the two states are exclusive.
    expect(wrapper.find('[data-state="empty-events"]').exists()).toBe(false)
  })

  it('falls back to the raw session id when no label is given', () => {
    const wrapper = mountWorkspace({ sessionId: 'sess-1', events: [], loading: false })
    expect(wrapper.get('[data-field="session-label"]').text()).toBe('sess-1')
  })

  it('arms the close confirmation before emitting close', async () => {
    const wrapper = mountWorkspace({
      sessionId: 'sess-1',
      sessionLabel: 'dsh @ 01234567',
      sessionFullLabel: 'dsh @ 0123456789abcdef',
      sendable: true,
      draft: '',
    })
    const closeButton = wrapper.get('[data-action="close-session"]')
    expect(closeButton.text()).toBe('释放')

    await closeButton.trigger('click')
    expect(wrapper.emitted('close')).toBeUndefined()
    expect(wrapper.get('[data-action="close-session"]').text()).toBe('确认释放？')
    expect(wrapper.get('[data-action="close-session"]').attributes()['data-confirming']).toBe('true')

    await wrapper.get('[data-action="close-session"]').trigger('click')
    expect(wrapper.emitted('close')).toHaveLength(1)
  })

  it('omits optional session header fields that are absent', () => {
    const wrapper = mountWorkspace({
      sessionId: 'sess-1',
      sessionLabel: 'dsh @ 01234567',
      sendable: true,
      draft: '',
    })
    expect(wrapper.find('[data-field="session-meta"]').exists()).toBe(false)
    expect(wrapper.find('[data-field="session-model"]').exists()).toBe(false)
  })

  it('renders header meta and gates the image entry on capability', () => {
    const wrapper = mountWorkspace({
      sessionId: 'sess-1',
      sessionLabel: 'dsh @ 01234567',
      sessionMeta: { sessionId: 'sess-1', agentId: 'dsh', nodeId: 'mac-mini', createdAt: 1, updatedAt: 2, durationLabel: '3 分钟', stateLabel: '进行中' },
      sessionCwd: '/work/proj',
      sessionModel: 'gpt-test',
      imageCapable: true,
      changedFiles: ['src/a.ts'],
      sendable: true,
      draft: '',
    })
    const meta = wrapper.get('[data-field="session-meta"]')
    expect(meta.text()).toContain('进行中')
    expect(meta.text()).toContain('dsh @ mac-mini')
    expect(meta.text()).toContain('cwd /work/proj')
    expect(meta.text()).toContain('已运行 3 分钟')
    expect(meta.text()).toContain('模型 gpt-test')
    expect(wrapper.find('[data-action="attach-image"]').exists()).toBe(true)
    expect(wrapper.text()).toContain('src/a.ts')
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
    expect(events[4]!.get('.fd-conversation__error-text').text()).toBe('上游连接已断开（transport）')
    expect(events[4]!.attributes('data-kind')).toBe('error')
    // An unknown kind with no text falls back to naming the kind.
    expect(events[5]!.get('.fd-conversation__unknown').text()).toBe('未渲染事件（mystery）')
    // An error with no text and no payload message falls back the same way.
    expect(events[6]!.get('.fd-conversation__error-text').text()).toBe('未渲染事件（error）')
    expect(events[6]!.attributes('data-kind')).toBe('error')
  })

  it('renders the payload message of an error event instead of the placeholder', () => {
    const wrapper = mountWorkspace({
      sessionId: 'sess-1',
      loading: false,
      events: [
        {
          seq: 1,
          kind: 'error',
          text: '',
          tool_call: null,
          payload_json: JSON.stringify({ message: '上游连接已断开（transport）', code: 'transport_closed' }),
        },
      ],
    })
    const block = wrapper.get('[data-field="error-event"]')
    expect(block.get('.fd-conversation__error-text').text()).toBe('上游连接已断开（transport）')
    expect(block.text()).not.toContain('未渲染事件（error）')
  })

  it('renders an already-parsed payload object message of an error event', () => {
    const wrapper = mountWorkspace({
      sessionId: 'sess-1',
      loading: false,
      events: [
        {
          seq: 1,
          kind: 'error',
          text: '',
          tool_call: null,
          // Compat: some producers hand over the parsed object, not the JSON string.
          payload_json: { message: '对象形态错误信息' } as unknown as string,
        },
      ],
    })
    expect(wrapper.get('.fd-conversation__error-text').text()).toBe('对象形态错误信息')
    expect(wrapper.text()).not.toContain('未渲染事件（error）')
  })

  it('falls back to the placeholder when the payload carries no message', () => {
    const wrapper = mountWorkspace({
      sessionId: 'sess-1',
      loading: false,
      events: [
        { seq: 1, kind: 'error', text: '', tool_call: null, payload_json: JSON.stringify({ code: 'x' }) },
        { seq: 2, kind: 'error', text: '', tool_call: null, payload_json: '不是 JSON' },
        { seq: 3, kind: 'error', text: '', tool_call: null, payload_json: '' },
      ],
    })
    const errors = wrapper.findAll('.fd-conversation__error-text')
    expect(errors).toHaveLength(3)
    expect(errors[0]!.text()).toBe('未渲染事件（error）')
    expect(errors[1]!.text()).toBe('未渲染事件（error）')
    expect(errors[2]!.text()).toBe('未渲染事件（error）')
  })

  it('falls back to the placeholder when the payload message is unusable', () => {
    const wrapper = mountWorkspace({
      sessionId: 'sess-1',
      loading: false,
      events: [
        { seq: 1, kind: 'error', text: '', tool_call: null, payload_json: JSON.stringify({ message: 42 }) },
        { seq: 2, kind: 'error', text: '', tool_call: null, payload_json: JSON.stringify({ message: '' }) },
        { seq: 3, kind: 'error', text: '', tool_call: null, payload_json: JSON.stringify(['a', 'b']) },
        { seq: 4, kind: 'error', text: '', tool_call: null, payload_json: { code: 'x' } as unknown as string },
      ],
    })
    const errors = wrapper.findAll('.fd-conversation__error-text')
    expect(errors).toHaveLength(4)
    for (const error of errors) {
      expect(error.text()).toBe('未渲染事件（error）')
    }
  })

  it('copies a plain-text diagnostic for an error event', async () => {
    const writeText = vi.fn(async (_text: string) => {})
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: { writeText },
    })
    const wrapper = mountWorkspace({
      sessionId: 'sess-1',
      loading: false,
      events: [
        {
          seq: 7,
          kind: 'error',
          text: '',
          tool_call: null,
          payload_json: JSON.stringify({ message: '上游连接已断开（transport）' }),
        },
      ],
    })
    await wrapper.get('[data-action="copy-error-diagnostic"]').trigger('click')
    await flushPromises()
    expect(writeText).toHaveBeenCalledTimes(1)
    const copied = String(writeText.mock.calls[0]?.[0])
    expect(copied).toContain('上游连接已断开（transport）')
    expect(copied).toContain('seq: 7')
    expect(wrapper.get('[data-field="error-copied"]').text()).toBe('已复制')
  })

  it('keeps selected text and hints Ctrl+C when every copy path is refused', async () => {
    // No clipboard API (insecure context) and execCommand refuses: copyText
    // returns 'selected'; the diagnostic must stay selected for manual copy
    // and the hint must show instead of a false "已复制".
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: undefined,
    })
    Object.defineProperty(document, 'execCommand', {
      configurable: true,
      value: vi.fn(() => false),
    })
    const wrapper = mountWorkspace({
      sessionId: 'sess-1',
      loading: false,
      events: [
        {
          seq: 9,
          kind: 'error',
          text: '上游 429 额度耗尽',
          tool_call: null,
          // Object-shaped payload exercises the JSON.stringify branch of
          // errorDiagnostic (normally a JSON string on the wire).
          payload_json: { message: '上游 429 额度耗尽' } as unknown as string,
        },
      ],
    })
    await wrapper.get('[data-action="copy-error-diagnostic"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-field="error-copied"]').exists()).toBe(false)
    expect(wrapper.get('[data-field="error-copy-hint"]').text()).toContain('已选中诊断文本')
    // The 'selected' fallback textarea stays in the DOM with the diagnostic.
    const selected = document.querySelector('textarea[aria-hidden="true"]')
    expect(selected).not.toBeNull()
    expect((selected as HTMLTextAreaElement).value).toContain('seq: 9')
    expect((selected as HTMLTextAreaElement).value).toContain('message: 上游 429 额度耗尽')
    selected?.remove()
  })

  it('copies a diagnostic without a message line when the error carries none', async () => {
    const writeText = vi.fn(async (_text: string) => {})
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: { writeText },
    })
    const wrapper = mountWorkspace({
      sessionId: 'sess-1',
      loading: false,
      events: [
        { seq: 1, kind: 'error', text: '', tool_call: null, payload_json: '' },
      ],
    })
    await wrapper.get('[data-action="copy-error-diagnostic"]').trigger('click')
    await flushPromises()
    expect(writeText).toHaveBeenCalledTimes(1)
    const copied = String(writeText.mock.calls[0]?.[0])
    expect(copied).toContain('seq: 1')
    expect(copied).toContain('kind: error')
    expect(copied).not.toContain('message:')
    expect(copied).not.toContain('payload_json:')
  })

  it('omits the payload line from a diagnostic when the event has none', async () => {
    const writeText = vi.fn(async (_text: string) => {})
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: { writeText },
    })
    const wrapper = mountWorkspace({
      sessionId: 'sess-1',
      loading: false,
      events: [
        { seq: 11, kind: 'error', text: '诊断文本故障', tool_call: null, payload_json: '' },
      ],
    })
    await wrapper.get('[data-action="copy-error-diagnostic"]').trigger('click')
    await flushPromises()
    expect(writeText).toHaveBeenCalledTimes(1)
    const copied = String(writeText.mock.calls[0]?.[0])
    expect(copied).toContain('seq: 11')
    expect(copied).toContain('message: 诊断文本故障')
    expect(copied).not.toContain('payload_json:')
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
