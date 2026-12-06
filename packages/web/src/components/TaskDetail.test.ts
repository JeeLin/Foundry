import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import TaskDetail from './TaskDetail.vue'

const task = {
  task_id: 'task-1', project_id: 'proj-1', title: '整理账单', prompt: '整理',
  done_when_criteria: null, done_when_description: '账单归档', allowed_node_ids_json: '[]',
  allowed_agent_ids_json: '[]', needs_human_acceptance: true, state: 'pending',
  failure_reason: null, created_at: 1, updated_at: 1,
}
const execution = {
  execution_id: 'exec-1', task_id: 'task-1', project_id: 'proj-1', node_id: 'node-a',
  agent_id: 'dsh', state: 'failed', reason: 'agent 退出', output_json: null,
  created_at: 1, started_at: 2, finished_at: 3,
}

describe('TaskDetail', () => {
  it('shows both done_when tracks and the human-acceptance decision', () => {
    const wrapper = mount(TaskDetail, { props: { task } })
    expect(wrapper.get('[data-field="done-when-description"]').text()).toBe('账单归档')
    expect(wrapper.get('[data-field="done-when-criteria"]').text()).toBe('—')
    expect(wrapper.get('[data-field="human-acceptance"]').text()).toBe('需要')
    expect(wrapper.text()).toContain('还没有执行。')
  })

  it('shows a scripted task without artificial acceptance and a failure reason', () => {
    const wrapper = mount(TaskDetail, {
      props: {
        task: {
          ...task, done_when_criteria: 'bun test', needs_human_acceptance: false,
          state: 'failed', failure_reason: '验收脚本失败',
        },
        executions: [execution],
      },
    })
    expect(wrapper.get('[data-field="done-when-criteria"]').text()).toBe('bun test')
    expect(wrapper.get('[data-field="human-acceptance"]').text()).toBe('不需要')
    expect(wrapper.get('[data-field="task-failure-reason"]').text()).toBe('验收脚本失败')
    expect(wrapper.get('[data-execution-id="exec-1"]').text()).toContain('失败')
    expect(wrapper.get('[data-execution-id="exec-1"]').text()).toContain('agent 退出')
  })

  it('shows an execution without a reason and the loading/error states', () => {
    const normal = mount(TaskDetail, {
      props: { task, executions: [{ ...execution, reason: null, state: 'done' }] },
    })
    expect(normal.get('[data-execution-id="exec-1"]').text()).toContain('已完成')

    const loading = mount(TaskDetail, { props: { task, loading: true } })
    expect(loading.get('[data-state="detail-loading"]').text()).toBe('正在读取执行记录…')
    const failed = mount(TaskDetail, { props: { task, error: '读取执行失败' } })
    expect(failed.get('[data-field="detail-error"]').text()).toBe('读取执行失败')
    expect(failed.find('[data-state="detail-loading"]').exists()).toBe(false)
  })
})
