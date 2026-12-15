import { afterEach, describe, expect, it, vi } from 'vitest'
import { mount } from '@vue/test-utils'
import TaskBoard from './TaskBoard.vue'

const task = {
  task_id: 'task-1', project_id: 'proj-1', title: '整理账单', prompt: '整理',
  done_when_description: '账单归档', state: 'pending',
  failure_reason: null, created_at: 1, updated_at: 1,
  allowed_node_ids_json: '[]', allowed_agent_ids_json: '[]',
}
const execution = {
  execution_id: 'exec-1', task_id: 'task-1', project_id: 'proj-1', node_id: 'node-a',
  agent_id: 'dsh', state: 'queued', reason: null, output_json: null,
  created_at: 1, started_at: null, finished_at: null,
}

describe('TaskBoard', () => {
  afterEach(() => {
    vi.useRealTimers()
  })

  // Wait seconds derive only from a running execution's started_at; pin the
  // clock so the rendered '等待 N 秒' can be asserted exactly.
  function pinClock(epochSeconds: number): void {
    vi.useFakeTimers()
    vi.setSystemTime(new Date(epochSeconds * 1000))
  }
  it('renders five columns, merges queued into todo and labels a task in its column', () => {
    const wrapper = mount(TaskBoard, {
      props: {
        tasks: [task, { ...task, task_id: 'task-2', state: 'queued' }],
        projectName: '资料整理',
      },
    })
    expect(wrapper.findAll('[data-state-column]').map((column) => column.attributes('data-state-column')))
      .toEqual(['pending', 'running', 'review', 'failed', 'done'])
    expect(wrapper.get('[data-state-column="pending"]').text()).toContain('整理账单')
    expect(wrapper.findAll('[data-state-column="pending"] [data-task-id]')).toHaveLength(2)
    expect(wrapper.get('[data-task-id="task-1"] [data-task-state]').text()).toBe('待派发')
    expect(wrapper.get('[data-field="human-acceptance"]').text()).toBe('账单归档')
    expect(wrapper.text()).not.toContain('%')
  })

  it('keeps the done column collapsed and shows no machine-criteria field', () => {
    const wrapper = mount(TaskBoard, {
      props: { tasks: [{ ...task, task_id: 'task-3', state: 'done' }] },
    })
    expect(wrapper.get('[data-state-column="done"]').element.tagName).toBe('DETAILS')
    expect(wrapper.get('[data-state-column="done"]').text()).toContain('整理账单')
    expect(wrapper.find('[data-state-column="done"] [data-field="human-acceptance"]').exists()).toBe(true)
    expect(wrapper.find('#fd-task-criteria').exists()).toBe(false)
  })

  it('shows wait seconds, last action and failure reasons on cards', () => {
    pinClock(1_700_000_100)
    const wrapper = mount(TaskBoard, {
      props: {
        tasks: [
          { ...task, state: 'running' },
          { ...task, task_id: 'task-2', state: 'failed', failure_reason: 'agent 退出码 1' },
        ],
        executions: [
          { ...execution, state: 'running', started_at: 1_700_000_088 },
          { ...execution, execution_id: 'exec-2', task_id: 'task-2', state: 'failed', reason: 'agent 退出' },
        ],
      },
    })
    // 100 - 88 = 12s from the real started_at, not a fabricated task field.
    expect(wrapper.get('[data-task-id="task-1"] [data-field="task-wait-seconds"]').text()).toBe('等待 12 秒')
    expect(wrapper.get('[data-task-id="task-1"] [data-field="task-last-action"]').text()).toBe('最后动作：执行中')
    expect(wrapper.get('[data-task-id="task-2"] [data-field="task-failure-reason"]').text()).toBe('agent 退出码 1')
    expect(wrapper.get('[data-task-id="task-2"] [data-field="task-last-action"]').text()).toBe('最后动作：agent 退出')
    expect(wrapper.find('[data-assign="task-1"]').exists()).toBe(false)
  })

  it('derives wait seconds from a running execution start time', () => {
    pinClock(1_700_000_100)
    const wrapper = mount(TaskBoard, {
      props: {
        tasks: [{ ...task, state: 'running' }],
        executions: [{ ...execution, state: 'running', started_at: 1_700_000_096 }],
      },
    })
    expect(wrapper.get('[data-field="task-wait-seconds"]').text()).toBe('等待 4 秒')
  })

  it('ignores an out-of-range execution start time', () => {
    const wrapper = mount(TaskBoard, {
      props: {
        tasks: [{ ...task, task_id: 'task-invalid-date', state: 'running' }],
        executions: [{ ...execution, task_id: 'task-invalid-date', state: 'running', started_at: Number.MAX_VALUE }],
      },
    })
    expect(wrapper.find('[data-field="task-wait-seconds"]').exists()).toBe(false)
    expect(wrapper.get('[data-field="task-last-action"]').text()).toBe('最后动作：执行中')
  })

  it('uses execution metadata and the newest execution when a task has none', () => {
    pinClock(1_700_000_100)
    const wrapper = mount(TaskBoard, {
      props: {
        tasks: [{ ...task, task_id: 'task-4', state: 'running' }],
        executions: [
          { ...execution, execution_id: 'old', task_id: 'task-4', created_at: 1, state: 'running', started_at: 1_700_000_093, reason: '旧动作' },
          { ...execution, execution_id: 'new', task_id: 'task-4', created_at: 3, state: 'running', started_at: 1_700_000_089, reason: '新动作' },
          { ...execution, execution_id: 'stale', task_id: 'task-4', created_at: 2, state: 'running', started_at: 1_700_000_001, reason: '过期动作' },
        ],
      },
    })
    pinClock(1_700_000_100)
    expect(wrapper.get('[data-field="task-wait-seconds"]').text()).toBe('等待 11 秒')
    expect(wrapper.get('[data-field="task-last-action"]').text()).toBe('最后动作：新动作')
  })

  it('shows failure reasons and retry affordances on failed tasks', () => {
    const wrapper = mount(TaskBoard, {
      props: { tasks: [{ ...task, state: 'failed', failure_reason: 'agent 退出码 1' }] },
    })
    expect(wrapper.get('[data-field="task-failure-reason"]').text()).toBe('agent 退出码 1')
    expect(wrapper.get('[data-retry="task-1"]').text()).toBe('重试')
    expect(wrapper.find('[data-assign="task-1"]').exists()).toBe(false)
  })

  it('emits assign, retry and detail actions with the task id', async () => {
    const wrapper = mount(TaskBoard, {
      props: { tasks: [task, { ...task, task_id: 'task-2', state: 'failed' }], executions: [execution] },
    })
    await wrapper.get('[data-assign="task-1"]').trigger('click')
    await wrapper.get('[data-retry="task-2"]').trigger('click')
    await wrapper.get('[data-open-task="task-1"]').trigger('click')
    expect(wrapper.emitted('assign')).toEqual([['task-1']])
    expect(wrapper.emitted('retry')).toEqual([['task-2']])
    expect(wrapper.emitted('open-task')).toEqual([['task-1']])
    expect(wrapper.get('[data-open-task="task-1"]').text()).toContain('1')
  })

  it('emits detail for a task in the collapsed done column', async () => {
    const wrapper = mount(TaskBoard, {
      props: {
        tasks: [
          { ...task, task_id: 'task-done', state: 'done' },
          { ...task, task_id: 'task-done-meta', state: 'done', failure_reason: '曾失败' },
          { ...task, task_id: 'task-done-empty-reason', state: 'done', failure_reason: '' },
        ],
        executions: [{ ...execution, task_id: 'task-done' }],
      },
    })
    // A done task has no running execution, so no wait line renders.
    expect(wrapper.find('[data-task-id="task-done-meta"] [data-field="task-wait-seconds"]').exists()).toBe(false)
    expect(wrapper.get('[data-task-id="task-done-meta"] [data-field="task-failure-reason"]').text()).toBe('曾失败')
    expect(wrapper.find('[data-task-id="task-done-empty-reason"] [data-field="task-failure-reason"]').exists()).toBe(false)
    await wrapper.get('[data-state-column="done"] [data-open-task="task-done"]').trigger('click')
    expect(wrapper.emitted('open-task')).toEqual([['task-done']])
  })

  it('marks the selected task without emitting any extra action', () => {
    const wrapper = mount(TaskBoard, {
      props: { tasks: [task], selectedTaskId: 'task-1' },
    })
    expect(wrapper.get('[data-task-id="task-1"]').classes()).toContain('fd-project-board__card--selected')
    expect(wrapper.emitted()).toEqual({})
  })

  it('shows demote on pending/review cards and emits the task id', async () => {
    const wrapper = mount(TaskBoard, {
      props: {
        tasks: [
          task,
          { ...task, task_id: 'task-2', state: 'review' },
          { ...task, task_id: 'task-3', state: 'running' },
          { ...task, task_id: 'task-4', state: 'failed' },
        ],
      },
    })
    expect(wrapper.get('[data-demote="task-1"]').text()).toBe('退回对话')
    expect(wrapper.find('[data-demote="task-2"]').exists()).toBe(true)
    expect(wrapper.find('[data-demote="task-3"]').exists()).toBe(false)
    expect(wrapper.find('[data-demote="task-4"]').exists()).toBe(false)
    await wrapper.get('[data-demote="task-2"]').trigger('click')
    expect(wrapper.emitted('demote')).toEqual([['task-2']])
  })

  it('shows loading and error states mutually exclusively', () => {
    const loading = mount(TaskBoard, { props: { loading: true } })
    expect(loading.get('[data-state="task-loading"]').text()).toBe('正在读取任务…')
    const failed = mount(TaskBoard, { props: { error: '任务放置冲突' } })
    expect(failed.get('[data-field="task-error"]').text()).toBe('任务放置冲突')
    expect(failed.find('[data-state="task-loading"]').exists()).toBe(false)
  })
})
