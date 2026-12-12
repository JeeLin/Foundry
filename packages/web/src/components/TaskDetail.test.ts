import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import TaskDetail from './TaskDetail.vue'

const task = {
  task_id: 'task-1', project_id: 'proj-1', title: '整理账单', prompt: '整理',
  done_when_description: '账单归档', state: 'pending',
  failure_reason: null, created_at: 1, updated_at: 1,
}
const execution = {
  execution_id: 'exec-1', task_id: 'task-1', project_id: 'proj-1', node_id: 'node-a',
  agent_id: 'dsh', state: 'failed', reason: 'agent 退出', output_json: null,
  created_at: 1, started_at: 2, finished_at: 3,
}

describe('TaskDetail', () => {
  it('shows the single human-readable acceptance description without dual tracks', () => {
    const wrapper = mount(TaskDetail, { props: { task } })
    expect(wrapper.get('[data-field="human-acceptance"]').text()).toBe('账单归档')
    expect(wrapper.find('[data-field="done-when-criteria"]').exists()).toBe(false)
    expect(wrapper.find('[data-field="done-when-script"]').exists()).toBe(false)
    expect(wrapper.find('[data-field="human-acceptance"]').find('[data-field]').exists()).toBe(false)
    expect(wrapper.text()).toContain('还没有执行。')
  })

  it('shows the execution/acceptance action section', () => {
    const wrapper = mount(TaskDetail, { props: { task } })
    expect(wrapper.find('[data-field="detail-breadcrumb"]').exists()).toBe(false)
    expect(wrapper.text()).toContain('执行 / 验收动作')
  })

  it('shows a failed task reason and execution history', () => {
    const wrapper = mount(TaskDetail, {
      props: {
        task: {
          ...task,
          state: 'failed', failure_reason: 'agent 退出码 1',
        },
        executions: [execution],
      },
    })
    expect(wrapper.get('[data-field="task-failure-reason"]').text()).toBe('agent 退出码 1')
    expect(wrapper.get('[data-execution-id="exec-1"]').text()).toContain('失败')
    expect(wrapper.get('[data-execution-id="exec-1"]').text()).toContain('agent 退出')
  })

  it('shows an execution without a reason and the loading/error states', () => {
    const normal = mount(TaskDetail, {
      props: { task, executions: [{ ...execution, reason: null, state: 'done' }] },
    })
    expect(normal.get('[data-execution-id="exec-1"]').text()).toContain('已完成')
    expect(normal.get('[data-execution-id="exec-1"]').text()).toContain('—')

    const loading = mount(TaskDetail, { props: { task, loading: true } })
    expect(loading.get('[data-state="detail-loading"]').text()).toBe('正在读取执行记录…')
    const failed = mount(TaskDetail, { props: { task, error: '读取执行失败' } })
    expect(failed.get('[data-field="detail-error"]').text()).toBe('读取执行失败')
    expect(failed.find('[data-state="detail-loading"]').exists()).toBe(false)
  })
})

describe('TaskDetail materialization variants', () => {
  it('renders known states with and without a message, and unknown states with a message', () => {
    const knownPlain = mount(TaskDetail, { props: { task, executions: [{ ...execution, output_json: JSON.stringify({ fd_materialization_state: '已生效' }) }] } })
    expect(knownPlain.find('[data-field="materialization"]').text()).toContain('已生效')

    const knownMsg = mount(TaskDetail, { props: { task, executions: [{ ...execution, output_json: JSON.stringify({ fd_materialization_state: '已生效', fd_materialization_message: '已放置到目标目录' }) }] } })
    expect(knownMsg.find('[data-field="materialization"]').text()).toContain('已生效：已放置到目标目录')

    const unknownMsg = mount(TaskDetail, { props: { task, executions: [{ ...execution, output_json: JSON.stringify({ fd_materialization_state: '怪状态', fd_materialization_message: '见日志' }) }] } })
    expect(unknownMsg.find('[data-field="materialization"]').text()).toContain('未知物化状态（怪状态）：见日志')
  })
})

describe('TaskDetail materialization', () => {
  it('renders the unsupported fixed copy and explicit fallbacks', () => {
    const unsupported = mount(TaskDetail, { props: { task, executions: [{ ...execution, output_json: JSON.stringify({ fd_materialization_state: '不支持', fd_materialization_message: '该 agent 未声明配置约定，未物化' }) }] } })
    expect(unsupported.find('[data-field="materialization"]').text()).toContain('该 agent 未声明配置约定，未物化')
    const unknown = mount(TaskDetail, { props: { task, executions: [{ ...execution, output_json: JSON.stringify({ fd_materialization_state: '怪状态' }) }] } })
    expect(unknown.find('[data-field="materialization"]').text()).toContain('未知物化状态（怪状态）')
    const missing = mount(TaskDetail, { props: { task, executions: [{ ...execution, output_json: null }] } })
    expect(missing.find('[data-field="materialization"]').text()).toContain('无物化信息')
  })
})
