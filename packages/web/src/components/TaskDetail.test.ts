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

describe('TaskDetail allow-lists (FD-03)', () => {
  const pendingTask = {
    ...task,
    allowed_node_ids_json: JSON.stringify(['node-a']),
    allowed_agent_ids_json: JSON.stringify(['dsh']),
  }
  const allowBindings = [
    { binding_id: 'bind-1', project_id: 'proj-1', node_id: 'node-a', root_path: '/repo', created_at: 1 },
    { binding_id: 'bind-2', project_id: 'proj-1', node_id: 'node-b', root_path: '/repo', created_at: 1 },
    { binding_id: 'bind-3', project_id: 'proj-other', node_id: 'node-c', root_path: '/repo', created_at: 1 },
  ]
  const allowDevices = [
    { node_id: 'node-a', fingerprint: 'aa', display_name: '书房机', status: 'online' as const, last_heartbeat: '刚刚', created_at: '2026-11-27' },
    { node_id: 'node-b', fingerprint: 'bb', display_name: '', status: 'offline' as const, last_heartbeat: '1小时前', created_at: '2026-11-27' },
  ]
  const allowAgents = [
    { scan_id: 'scan-1', node_id: 'node-a', agent_id: 'dsh', state: 'ready' as never, capabilities: [], note: null, detected_bin: null, is_custom: false, scanned_at: '2026-12-03T00:00:00Z' },
    { scan_id: 'scan-2', node_id: 'node-b', agent_id: 'dsh', state: 'ready' as never, capabilities: [], note: null, detected_bin: null, is_custom: false, scanned_at: '2026-12-03T00:00:00Z' },
    { scan_id: 'scan-3', node_id: 'node-b', agent_id: 'claude', state: 'ready' as never, capabilities: [], note: null, detected_bin: null, is_custom: false, scanned_at: '2026-12-03T00:00:00Z' },
  ]

  it('renders both multi-selects in pending, pre-checks the saved lists, and scopes nodes to bound devices', () => {
    const wrapper = mount(TaskDetail, {
      props: { task: pendingTask, bindings: allowBindings, devices: allowDevices, agents: allowAgents },
    })
    expect(wrapper.find('[data-group="task-allowlist"]').exists()).toBe(true)
    expect(wrapper.find('[data-group="task-allowlist-readonly"]').exists()).toBe(false)
    // Only this project's bound devices are offered (node-c belongs elsewhere).
    expect(wrapper.find('[data-field="allow-node-node-a"]').exists()).toBe(true)
    expect(wrapper.find('[data-field="allow-node-node-b"]').exists()).toBe(true)
    expect(wrapper.find('[data-field="allow-node-node-c"]').exists()).toBe(false)
    expect(wrapper.find('[data-field="allow-node-node-a"]').element.parentElement?.textContent).toContain('书房机（在线）')
    expect(wrapper.find('[data-field="allow-node-node-b"]').element.parentElement?.textContent).toContain('node-b（离线）')
    // Agent ids are de-duplicated across scanned rows.
    expect(wrapper.findAll('[data-field="allow-agent-dsh"]')).toHaveLength(1)
    expect(wrapper.find('[data-field="allow-agent-claude"]').exists()).toBe(true)
    // Saved selection is pre-checked from the task row.
    expect((wrapper.get('[data-field="allow-node-node-a"]').element as HTMLInputElement).checked).toBe(true)
    expect((wrapper.get('[data-field="allow-node-node-b"]').element as HTMLInputElement).checked).toBe(false)
    expect((wrapper.get('[data-field="allow-agent-dsh"]').element as HTMLInputElement).checked).toBe(true)
    expect((wrapper.get('[data-field="allow-agent-claude"]').element as HTMLInputElement).checked).toBe(false)
    // No change yet: the save button stays disabled.
    expect((wrapper.get('[data-action="save-allow-lists"]').element as HTMLButtonElement).disabled).toBe(true)
  })

  it('emits update-allow-lists with the edited lists on save', async () => {
    const wrapper = mount(TaskDetail, {
      props: { task: pendingTask, bindings: allowBindings, devices: allowDevices, agents: allowAgents },
    })
    await wrapper.get('[data-field="allow-node-node-b"]').setValue(true)
    await wrapper.get('[data-field="allow-agent-dsh"]').setValue(false)
    await wrapper.get('[data-field="allow-agent-claude"]').setValue(true)
    expect((wrapper.get('[data-action="save-allow-lists"]').element as HTMLButtonElement).disabled).toBe(false)
    await wrapper.get('[data-action="save-allow-lists"]').trigger('click')
    expect(wrapper.emitted('update-allow-lists')).toEqual([[
      { allowed_node_ids: ['node-a', 'node-b'], allowed_agent_ids: ['claude'] },
    ]])
  })

  it('guards the save: clean lists and an in-flight save never emit', async () => {
    const saving = mount(TaskDetail, {
      props: { task: pendingTask, bindings: allowBindings, devices: allowDevices, agents: allowAgents, allowListSaving: true },
    })
    expect(saving.get('[data-field="allowlist-saving"]').text()).toContain('正在保存白名单')
    expect((saving.get('[data-action="save-allow-lists"]').element as HTMLButtonElement).disabled).toBe(true)
    // Dispatch on the DOM directly: Vue Test Utils skips `trigger` on a
    // disabled element, so force-enable first to prove the function guard,
    // not the template.
    ;(saving.get('[data-action="save-allow-lists"]').element as HTMLButtonElement).disabled = false
    await saving.get('[data-field="allow-node-node-b"]').setValue(true)
    await saving.get('[data-action="save-allow-lists"]').trigger('click')
    expect(saving.emitted('update-allow-lists')).toBeUndefined()

    // Disabled-button guard: a clean (non-dirty) pending form's button is
    // disabled; even a forced click must not emit (submit guard).
    const clean = mount(TaskDetail, {
      props: { task: pendingTask, bindings: allowBindings, devices: allowDevices, agents: allowAgents },
    })
    expect((clean.get('[data-action="save-allow-lists"]').element as HTMLButtonElement).disabled).toBe(true)
    ;(clean.get('[data-action="save-allow-lists"]').element as HTMLButtonElement).disabled = false
    await clean.get('[data-action="save-allow-lists"]').trigger('click')
    expect(clean.emitted('update-allow-lists')).toBeUndefined()
  })

  it('syncs the draft back when the task prop is refreshed from the server', async () => {
    const wrapper = mount(TaskDetail, {
      props: { task: pendingTask, bindings: allowBindings, devices: allowDevices, agents: allowAgents },
    })
    await wrapper.get('[data-field="allow-node-node-b"]').setValue(true)
    expect((wrapper.get('[data-field="allow-node-node-b"]').element as HTMLInputElement).checked).toBe(true)
    await wrapper.setProps({
      task: {
        ...pendingTask,
        allowed_node_ids_json: JSON.stringify(['node-b']),
        allowed_agent_ids_json: JSON.stringify([]),
      },
    })
    expect((wrapper.get('[data-field="allow-node-node-a"]').element as HTMLInputElement).checked).toBe(false)
    expect((wrapper.get('[data-field="allow-node-node-b"]').element as HTMLInputElement).checked).toBe(true)
    expect((wrapper.get('[data-field="allow-agent-dsh"]').element as HTMLInputElement).checked).toBe(false)
    expect((wrapper.get('[data-action="save-allow-lists"]').element as HTMLButtonElement).disabled).toBe(true)
  })

  it('shows the saved lists read-only outside pending and offers no editing entry', () => {
    const wrapper = mount(TaskDetail, {
      props: {
        task: { ...pendingTask, state: 'running' },
        bindings: allowBindings, devices: allowDevices, agents: allowAgents,
      },
    })
    expect(wrapper.find('[data-group="task-allowlist"]').exists()).toBe(false)
    expect(wrapper.find('[data-group="task-allowlist-readonly"]').exists()).toBe(true)
    expect(wrapper.get('[data-field="allowed-node-readonly"]').text()).toBe('node-a')
    expect(wrapper.get('[data-field="allowed-agent-readonly"]').text()).toBe('dsh')
    expect(wrapper.find('[data-action="save-allow-lists"]').exists()).toBe(false)
    expect(wrapper.findAll('input[type="checkbox"]')).toHaveLength(0)

    const empty = mount(TaskDetail, {
      props: { task: { ...task, state: 'done' }, bindings: [], devices: [], agents: [] },
    })
    expect(empty.get('[data-field="allowed-node-readonly"]').text()).toBe('（未设置）')
    expect(empty.get('[data-field="allowed-agent-readonly"]').text()).toBe('（未设置）')
  })

  it('treats malformed allow-list JSON as empty and drops non-string entries', () => {
    const bad = mount(TaskDetail, {
      props: {
        task: {
          ...task, state: 'running',
          allowed_node_ids_json: 'not-json',
          allowed_agent_ids_json: JSON.stringify(['dsh', 42, null]),
        },
        bindings: allowBindings, devices: allowDevices, agents: allowAgents,
      },
    })
    expect(bad.get('[data-field="allowed-node-readonly"]').text()).toBe('（未设置）')
    expect(bad.get('[data-field="allowed-agent-readonly"]').text()).toBe('dsh')

    const mismatch = mount(TaskDetail, {
      props: {
        task: {
          ...task,
          allowed_node_ids_json: JSON.stringify({ node: 'node-a' }),
          allowed_agent_ids_json: '"dsh"',
        },
        bindings: allowBindings, devices: allowDevices, agents: allowAgents,
      },
    })
    expect((mismatch.get('[data-field="allow-node-node-a"]').element as HTMLInputElement).checked).toBe(false)
    expect((mismatch.get('[data-field="allow-agent-dsh"]').element as HTMLInputElement).checked).toBe(false)
  })

  it('surfaces a save failure (409 hint) through the detail error slot', () => {
    const wrapper = mount(TaskDetail, {
      props: {
        task: pendingTask, bindings: allowBindings, devices: allowDevices, agents: allowAgents,
        error: '任务已不是待派发状态，无法修改白名单，请刷新后重试',
      },
    })
    expect(wrapper.get('[data-field="detail-error"]').text()).toBe('任务已不是待派发状态，无法修改白名单，请刷新后重试')
  })
})
