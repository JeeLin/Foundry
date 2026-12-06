import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import TaskBoard from './TaskBoard.vue'
import { TASK_STATES } from '../stage1-state'

const task = {
  task_id: 'task-1', project_id: 'proj-1', title: '整理账单', prompt: '整理',
  done_when_criteria: null, done_when_description: '账单归档', allowed_node_ids_json: '[]',
  allowed_agent_ids_json: '[]', needs_human_acceptance: true, state: 'pending',
  failure_reason: null, created_at: 1, updated_at: 1,
}
const execution = {
  execution_id: 'exec-1', task_id: 'task-1', project_id: 'proj-1', node_id: 'node-a',
  agent_id: 'dsh', state: 'queued', reason: null, output_json: null,
  created_at: 1, started_at: null, finished_at: null,
}

describe('TaskBoard', () => {
  it('renders all six state columns and labels a task in its column', () => {
    const wrapper = mount(TaskBoard, { props: { tasks: [task], projectName: '资料整理' } })
    expect(wrapper.findAll('[data-state-column]').map((column) => column.attributes('data-state-column'))).toEqual([...TASK_STATES])
    expect(wrapper.get('[data-state-column="pending"]').text()).toContain('整理账单')
    expect(wrapper.get('[data-task-id="task-1"] [data-task-state]').text()).toBe('待派发')
    expect(wrapper.get('.fd-page__title').text()).toBe('资料整理 · 任务看板')
    expect(wrapper.get('.fd-page__title').text()).not.toContain('%')
  })

  it('shows the human-acceptance badge only for description-only tasks', () => {
    const scripted = mount(TaskBoard, {
      props: { tasks: [{ ...task, done_when_criteria: 'bun test', needs_human_acceptance: false }] },
    })
    expect(scripted.find('[data-field="human-acceptance"]').exists()).toBe(false)

    const blankCriteria = mount(TaskBoard, {
      props: { tasks: [{ ...task, done_when_criteria: '   ', needs_human_acceptance: true }] },
    })
    expect(blankCriteria.get('[data-field="human-acceptance"]').text()).toBe('需人工验收')
  })

  it('shows failure reasons and retry affordances on failed tasks', () => {
    const wrapper = mount(TaskBoard, {
      props: { tasks: [{ ...task, state: 'failed', failure_reason: 'agent 退出码 1' }] },
    })
    expect(wrapper.get('[data-field="task-failure-reason"]').text()).toBe('agent 退出码 1')
    expect(wrapper.get('[data-retry="task-1"]').text()).toBe('重试')
    expect(wrapper.find('[data-assign="task-1"]').exists()).toBe(false)
  })

  it('creates a task with both done_when tracks and resets the form', async () => {
    const wrapper = mount(TaskBoard)
    await wrapper.get('#fd-task-title').setValue('新任务')
    await wrapper.get('#fd-task-done-description').setValue('完成归档')
    await wrapper.get('#fd-task-prompt').setValue('归档本月账单')
    await wrapper.get('#fd-task-criteria').setValue('bun test')
    await wrapper.get('[data-field="create-task"]').trigger('submit')

    expect(wrapper.emitted('create-task')).toEqual([[{
      title: '新任务', prompt: '归档本月账单', done_when_description: '完成归档', done_when_criteria: 'bun test',
    }]])
    expect((wrapper.get('#fd-task-title').element as HTMLInputElement).value).toBe('')
    expect((wrapper.get('#fd-task-criteria').element as HTMLInputElement).value).toBe('')
  })

  it('does not create a task with a blank required field', async () => {
    const wrapper = mount(TaskBoard)
    await wrapper.get('[data-field="create-task"]').trigger('submit')
    expect(wrapper.emitted('create-task')).toBeUndefined()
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

  it('shows loading and error states mutually exclusively', () => {
    const loading = mount(TaskBoard, { props: { loading: true } })
    expect(loading.get('[data-state="task-loading"]').text()).toBe('正在读取任务…')
    const failed = mount(TaskBoard, { props: { error: '任务放置冲突' } })
    expect(failed.get('[data-field="task-error"]').text()).toBe('任务放置冲突')
    expect(failed.find('[data-state="task-loading"]').exists()).toBe(false)
  })
})
