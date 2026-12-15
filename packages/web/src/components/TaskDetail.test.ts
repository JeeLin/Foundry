import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import TaskDetail from './TaskDetail.vue'

const task = {
  task_id: 'task-1', project_id: 'proj-1', title: '整理账单', prompt: '整理',
  done_when_description: '账单归档', state: 'pending',
  failure_reason: null, created_at: 1, updated_at: 1,
  allowed_node_ids_json: '[]', allowed_agent_ids_json: '[]',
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

const credential = {
  credential_id: 'cred-1', repo_id: 'repo-1', kind: 'token', username: 'acme-bot',
  fingerprint: 'ab12cd', created_at: 1,
}
const divergedDiff = {
  task_id: 'task-1', branch_name: 'fd/task-1', base_sha: 'base1', head_sha: 'head1',
  divergence: 'diverged', diff_text: '+变更',
}
const cleanDiff = {
  task_id: 'task-1', branch_name: 'fd/task-1', base_sha: 'base1', head_sha: 'head1',
  divergence: null, diff_text: '',
}
const branchlessDiff = {
  task_id: 'task-1', branch_name: null, base_sha: 'base1', head_sha: 'head1',
  divergence: null, diff_text: '+主干变更',
}
const pullRemote = {
  remote_id: 'remote-1', repo_id: 'repo-1', name: 'origin',
  url: 'git@example.com:acme/widgets.git', policy: 'pull',
  is_push_default: false, is_pull_default: true,
  last_fetched_sha: null, divergence: null, suggestion: null,
  created_at: 1, updated_at: 1,
}
const pushRemoteRow = { ...pullRemote, remote_id: 'remote-2', name: 'upstream', policy: 'push_pull' as const }
const divergedRemote = { ...pullRemote, remote_id: 'remote-3', name: 'fork', divergence: 'diverged' }

describe('TaskDetail code branch', () => {
  it('shows the branch block only when a diff exists or loads or errors', () => {
    const clean = mount(TaskDetail, { props: { task } })
    expect(clean.find('[data-group="task-branch"]').exists()).toBe(false)

    const loading = mount(TaskDetail, { props: { task, diffLoading: true } })
    expect(loading.find('[data-group="task-branch"]').exists()).toBe(true)
    expect(loading.get('[data-state="diff-loading"]').text()).toBe('正在读取 diff…')

    const failed = mount(TaskDetail, { props: { task, diffError: '读取 diff 失败' } })
    expect(failed.find('[data-group="task-branch"]').exists()).toBe(true)
    expect(failed.get('[data-field="diff-error"]').text()).toBe('读取 diff 失败')

    const found = mount(TaskDetail, { props: { task, diff: divergedDiff } })
    expect(found.find('[data-group="task-branch"]').exists()).toBe(true)
    expect(found.get('[data-field="branch-name"]').text()).toBe('fd/task-1')
    expect(found.get('[data-field="base-sha"]').text()).toBe('base1')
    expect(found.get('[data-field="head-sha"]').text()).toBe('head1')
    expect(found.get('[data-field="diff-divergence"]').text()).toBe('已分叉')
    expect(found.get('[data-field="divergence-hint"]').text()).toContain('FD_DIVERGENCE_FD_TASK_1')
    expect(found.get('[data-field="diff-text"]').text()).toBe('+变更')
  })

  it('renders the diff without a branch row when the diff has no branch', () => {
    const wrapper = mount(TaskDetail, { props: { task, diff: branchlessDiff } })
    expect(wrapper.find('[data-group="task-branch"]').exists()).toBe(true)
    expect(wrapper.find('[data-field="branch-name"]').exists()).toBe(false)
    expect(wrapper.get('[data-field="base-sha"]').text()).toBe('base1')
    expect(wrapper.get('[data-field="head-sha"]').text()).toBe('head1')
    expect(wrapper.get('[data-field="diff-text"]').text()).toBe('+主干变更')
    expect(wrapper.find('[data-field="divergence-hint"]').exists()).toBe(false)
  })

  it('shows the honest empty-diff note and hides the divergence hint when clean', () => {
    const wrapper = mount(TaskDetail, { props: { task, diff: cleanDiff } })
    expect(wrapper.get('[data-field="diff-text"]').text()).toBe('（与基线无差异）')
    expect(wrapper.find('[data-field="diff-divergence"]').exists()).toBe(false)
    expect(wrapper.find('[data-field="divergence-hint"]').exists()).toBe(false)
  })

  it('emits push for a pushable remote once credentials exist', async () => {
    const wrapper = mount(TaskDetail, {
      props: { task, diff: cleanDiff, remotes: [pushRemoteRow], credentials: [credential] },
    })
    await wrapper.get('[data-action="push-remote-2"]').trigger('click')
    expect(wrapper.emitted('push')).toEqual([['remote-2']])
  })

  it('hides push for a pull-only remote and links configure when no credentials exist', () => {
    const pullOnly = mount(TaskDetail, {
      props: { task, diff: cleanDiff, remotes: [pullRemote], credentials: [credential] },
    })
    expect(pullOnly.find('[data-action="push-remote-1"]').exists()).toBe(false)
    expect(pullOnly.get('[data-remote-id="remote-1"]').text()).toContain('origin')

    const unconfigured = mount(TaskDetail, {
      props: { task, diff: cleanDiff, remotes: [pushRemoteRow], credentials: [] },
    })
    expect(unconfigured.get('[data-remote-id="remote-2"]').text()).toContain('未绑定凭证，请先在项目页代码区添加凭证')
    expect(unconfigured.find('[data-action="push-remote-2"]').exists()).toBe(false)
  })

  it('shows the diverged hint instead of push for a diverged remote', () => {
    const wrapper = mount(TaskDetail, {
      props: { task, diff: cleanDiff, remotes: [divergedRemote], credentials: [credential] },
    })
    expect(wrapper.get('[data-remote-id="remote-3"]').text()).toContain('上游已分叉，需人工处理')
    expect(wrapper.find('[data-action="push-remote-3"]').exists()).toBe(false)
    expect(wrapper.find('[data-field="remote-suggestion"]').exists()).toBe(false)
  })

  it('shows the Hub merge command when the diverged remote carries one', () => {
    const suggestion = 'git fetch fork && git merge fork/main'
    const wrapper = mount(TaskDetail, {
      props: {
        task,
        diff: cleanDiff,
        remotes: [{ ...divergedRemote, suggestion }],
        credentials: [credential],
      },
    })
    expect(wrapper.get('[data-field="remote-suggestion"]').text()).toBe(suggestion)
  })

  it('shows feedback synced from the push action', () => {
    const wrapper = mount(TaskDetail, {
      props: { task, diff: cleanDiff, feedback: '已排队（outbox-1 · pending）' },
    })
    expect(wrapper.get('[data-field="push-feedback"]').text()).toBe('已排队（outbox-1 · pending）')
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
