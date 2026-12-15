import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import { nextTick } from 'vue'
import ProjectPage from './ProjectPage.vue'

const project = {
  project_id: 'proj-1',
  name: '资料整理',
  has_code: false,
  status: 'active',
  created_at: 1,
  archived_at: null,
}
const archived = { ...project, project_id: 'proj-2', name: '旧项目', status: 'archived' }
const binding = {
  binding_id: 'bind-1', project_id: 'proj-1', node_id: 'node-a', root_path: '/srv/project', created_at: 1,
}
const task = {
  task_id: 'task-1', project_id: 'proj-1', title: '整理账单', prompt: '整理',
  done_when_description: '账单归档', state: 'pending',
  failure_reason: null, created_at: 1, updated_at: 1,
  allowed_node_ids_json: '[]', allowed_agent_ids_json: '["dsh"]',
}
const execution = {
  execution_id: 'exec-1', task_id: 'task-1', project_id: 'proj-1', node_id: 'node-a',
  agent_id: 'dsh', state: 'queued', reason: null, output_json: null,
  created_at: 1, started_at: null, finished_at: null,
}
const codeProject = { ...project, has_code: true }
const repo = {
  repo_id: 'repo-1', project_id: 'proj-1', storage_path: '/data/repos/repo-1',
  default_branch: 'main', created_at: 1,
}
const credential = {
  credential_id: 'cred-1', repo_id: 'repo-1', kind: 'token', username: 'acme-bot',
  fingerprint: 'ab12cd', created_at: 1,
}
const remote = {
  remote_id: 'remote-1', repo_id: 'repo-1', name: 'origin',
  url: 'git@example.com:acme/widgets.git', policy: 'pull',
  is_push_default: false, is_pull_default: true,
  last_fetched_sha: null, divergence: 'diverged', suggestion: null,
  created_at: 1, updated_at: 1,
}
const outboxEntry = {
  outbox_id: 'outbox-1', kind: 'sync_remote', project_id: 'proj-1',
  session_id: null, execution_id: null, payload_json: '{}',
  state: 'failed', attempts: 2, last_error: 'git fetch 失败', next_attempt_at: null,
  idempotency_key: 'k1',
}

const newProjectField = (wrapper: ReturnType<typeof mount>) => wrapper.find('[data-field="create-project"]')
const newTaskField = (wrapper: ReturnType<typeof mount>) => wrapper.find('[data-field="create-task"]')

describe('ProjectPage', () => {
  it('opens the new-project mode and creates a trimmed project with the code-area switch', async () => {
    const wrapper = mount(ProjectPage)
    expect(newProjectField(wrapper).exists()).toBe(false)
    await wrapper.get('[data-field="new-project"]').trigger('click')

    const name = wrapper.get('#fd-project-name')
    ;(name.element as HTMLInputElement).value = '  新项目  '
    await name.trigger('input')
    await wrapper.get('#fd-project-has-code').setValue(true)
    await newProjectField(wrapper).trigger('submit')

    expect(wrapper.emitted('create-project')).toEqual([[{ name: '新项目', has_code: true }]])
    // After submit the component returns to the list mode; its header copy is
    // the collapsed `项目`, not the former `新建项目`.
    expect(wrapper.get('.fd-project__title').text()).toBe('项目')
  })

  it('shows the code-area switch with a short explanation', async () => {
    const wrapper = mount(ProjectPage)
    await wrapper.get('[data-field="new-project"]').trigger('click')
    expect(wrapper.text()).toContain('启用代码区')
    expect(wrapper.text()).toContain('为项目启用代码区（Hub 裸仓库与远端绑定）。')
    expect(wrapper.text()).not.toContain('项目可归档，不可删除。')
    expect(wrapper.text()).not.toContain('设备和 agent 的范围由项目设置统一管理。')
    expect(wrapper.find('#fd-project-shape').exists()).toBe(false)
    expect(wrapper.text()).not.toContain('三形态')
  })

  it('does not create a blank project', async () => {
    const wrapper = mount(ProjectPage)
    await wrapper.get('[data-field="new-project"]').trigger('click')
    await newProjectField(wrapper).trigger('submit')
    expect(wrapper.emitted('create-project')).toBeUndefined()
  })

  it('returns from the creation form to the list when no project is selected', async () => {
    for (const selectedProjectId of [null, '']) {
      const wrapper = mount(ProjectPage, { props: { selectedProjectId } })
      await wrapper.get('[data-field="new-project"]').trigger('click')
      expect(newProjectField(wrapper).exists()).toBe(true)
      const back = wrapper.findAll('button').find((button) => button.text() === '返回')
      expect(back).toBeDefined()
      await back?.trigger('click')
      expect(newProjectField(wrapper).exists()).toBe(false)
      expect(wrapper.get('.fd-project__title').text()).toBe('项目')
      wrapper.unmount()
    }
  })

  it('shows active projects with bindings, archived projects and an empty hint', () => {
    const empty = mount(ProjectPage)
    expect(empty.text()).toContain('还没有项目')
    expect(empty.text()).not.toContain('先给第一批任务建一个归属')
    expect(empty.find('[data-group="archived-projects"]').exists()).toBe(false)

    const wrapper = mount(ProjectPage, {
      props: { projects: [project, archived], bindings: [binding] },
    })
    const card = wrapper.get('[data-project-id="proj-1"]')
    const terms = card.findAll('dt').map((node) => node.text())
    expect(terms).toContain('代码区')
    expect(terms).toContain('项目 ID')
    expect(terms).toContain('核心目录')
    expect(card.get('[data-field="code-area-badge"]').text()).toBe('未启用')
    expect(card.get('[data-field="binding-dir"]').text()).toContain('设备 node-a')
    expect(card.get('[data-field="binding-dir"]').text()).toContain('/srv/project')
    expect(wrapper.get('[data-group="archived-projects"]').text()).toContain('旧项目')
  })

  it('emits restore-project from the archived list restore button', async () => {
    const wrapper = mount(ProjectPage, {
      props: { projects: [archived] },
    })
    const restore = wrapper.get('[data-field="restore-project"]')
    expect(restore.text()).toBe('还原')
    expect(restore.attributes('data-restore-project')).toBe('proj-2')
    await restore.trigger('click')
    expect(wrapper.emitted('restore-project')).toEqual([['proj-2']])
  })

  it('shows an enabled code-area flag on a project', () => {
    const wrapper = mount(ProjectPage, {
      props: { projects: [{ ...project, has_code: true }] },
    })
    const card = wrapper.get('[data-project-id="proj-1"]')
    expect(card.findAll('dt').map((node) => node.text())).toContain('代码区')
    expect(card.get('[data-field="code-area-badge"]').text()).toBe('已启用')
  })

  it('shows unbound projects without a binding row', () => {
    const wrapper = mount(ProjectPage, { props: { projects: [project] } })
    const card = wrapper.get('[data-project-id="proj-1"]')
    expect(card.findAll('dt').map((node) => node.text())).toContain('核心目录')
    expect(card.text()).toContain('未绑定设备')
    expect(card.find('[data-field="binding-dir"]').exists()).toBe(false)
  })

  it('opens the task board for the chosen project', async () => {
    const wrapper = mount(ProjectPage, { props: { projects: [project] } })
    await wrapper.get('[data-open-task="proj-1"]').trigger('click')
    expect(wrapper.emitted('open-task')).toEqual([['proj-1']])
  })

  it('renders the project board with switch, archive and five columns', () => {
    const wrapper = mount(ProjectPage, {
      props: {
        projects: [project, archived],
        selectedProjectId: 'proj-1',
        tasks: [task],
        executions: [execution],
      },
    })
    expect(wrapper.find('[data-field="project-breadcrumb"]').exists()).toBe(false)
    // The switch sits with the title, not in the right-hand toolbar.
    expect(wrapper.find('.fd-project__title-row [data-field="project-switch"]').exists()).toBe(true)
    expect(wrapper.find('.fd-project__toolbar [data-field="project-switch"]').exists()).toBe(false)
    // Exactly one of each toolbar button; the archive action itself is
    // exercised by the switch/archive tests below.
    expect(wrapper.findAll('[data-field="archive-project"]')).toHaveLength(1)
    expect(wrapper.findAll('[data-field="new-project"]')).toHaveLength(1)
    expect(wrapper.findAll('[data-field="new-task"]')).toHaveLength(1)
    expect(wrapper.get('label[for="fd-project-switch"] .fd-visually-hidden').text()).toBe('项目')
    expect(wrapper.findAll('[data-state-column]').map((column) => column.attributes('data-state-column')))
      .toEqual(['pending', 'running', 'review', 'failed', 'done'])
    expect(wrapper.text()).not.toContain('不编进度百分比')
    expect(wrapper.text()).not.toContain('%')
  })

  it('emits project switch and archive actions from the project board', async () => {
    // The switch lists active projects only, so the switch target must be
    // active to be a real <option> in the select.
    const switchable = { ...project, project_id: 'proj-2', name: '另一项目' }
    const wrapper = mount(ProjectPage, {
      props: { projects: [project, switchable], selectedProjectId: 'proj-1' },
    })
    const select = wrapper.get('[data-field="project-switch"]')
    ;(select.element as HTMLSelectElement).value = 'proj-2'
    await select.trigger('change')
    // Archive is two-step: the first click only arms the confirmation.
    await wrapper.get('[data-field="archive-project"]').trigger('click')
    expect(wrapper.emitted('archive-project')).toBeUndefined()
    expect(wrapper.get('[data-field="archive-project"]').text()).toBe('确认归档？')
    await wrapper.get('[data-field="archive-project"]').trigger('click')
    expect(wrapper.emitted('select-project')).toEqual([['proj-2']])
    expect(wrapper.emitted('archive-project')).toEqual([['proj-1']])
  })

  it('resets the archive confirmation when the selected project changes', async () => {
    const other = { ...project, project_id: 'proj-2', name: '另一项目' }
    const wrapper = mount(ProjectPage, {
      props: { projects: [project, other], selectedProjectId: 'proj-1' },
    })
    await wrapper.get('[data-field="archive-project"]').trigger('click')
    expect(wrapper.get('[data-field="archive-project"]').text()).toBe('确认归档？')
    await wrapper.setProps({ selectedProjectId: 'proj-2' })
    await nextTick()
    expect(wrapper.get('[data-field="archive-project"]').text()).toBe('归档项目')
    await wrapper.get('[data-field="archive-project"]').trigger('click')
    expect(wrapper.emitted('archive-project')).toBeUndefined()
  })

  it('keeps list mode when the selection stays empty', async () => {
    const wrapper = mount(ProjectPage, {
      props: { projects: [project], selectedProjectId: null },
    })
    expect(wrapper.find('[data-field="project-switch"]').exists()).toBe(false)
    await wrapper.setProps({ selectedProjectId: null })
    await nextTick()
    expect(wrapper.find('[data-field="project-switch"]').exists()).toBe(false)
    expect(wrapper.find('[data-field="new-project"]').exists()).toBe(true)
  })

  it('requires a fresh two-click confirmation after the selection is re-made', async () => {
    const wrapper = mount(ProjectPage, {
      props: { projects: [project], selectedProjectId: 'proj-1' },
    })
    await wrapper.get('[data-field="archive-project"]').trigger('click')
    expect(wrapper.get('[data-field="archive-project"]').text()).toBe('确认归档？')
    expect(wrapper.emitted('archive-project')).toBeUndefined()
    await wrapper.setProps({ selectedProjectId: null })
    await nextTick()
    // The board (and its archive button) leaves the DOM once the selection
    // clears, so the armed state cannot be confirmed without re-selecting.
    expect(wrapper.find('[data-field="archive-project"]').exists()).toBe(false)
    // Re-selecting resets the arm (watcher): a fresh two-click sequence is
    // required before anything emits.
    await wrapper.setProps({ selectedProjectId: 'proj-1' })
    await nextTick()
    expect(wrapper.get('[data-field="archive-project"]').text()).toBe('归档项目')
    await wrapper.get('[data-field="archive-project"]').trigger('click')
    expect(wrapper.emitted('archive-project')).toBeUndefined()
    await wrapper.get('[data-field="archive-project"]').trigger('click')
    expect(wrapper.emitted('archive-project')).toEqual([['proj-1']])
  })

  it('shows the loading line when tasks are loading without an error', async () => {
    const wrapper = mount(ProjectPage, {
      props: { projects: [project], selectedProjectId: 'proj-1', loading: true },
    })
    expect(wrapper.find('[data-state="project-loading"]').exists()).toBe(true)
    expect(wrapper.get('[data-state="project-loading"]').text()).toBe('正在读取任务…')
    expect(wrapper.find('[data-field="project-error"]').exists()).toBe(false)
  })

  it('returns to the project list when the selection is cleared', async () => {
    const wrapper = mount(ProjectPage, {
      props: { projects: [project], selectedProjectId: 'proj-1' },
    })
    expect(wrapper.find('[data-field="project-switch"]').exists()).toBe(true)
    await wrapper.setProps({ selectedProjectId: null })
    await nextTick()
    expect(wrapper.find('[data-field="project-switch"]').exists()).toBe(false)
    expect(wrapper.find('[data-field="new-project"]').exists()).toBe(true)
  })

  it('shows the placeholder option while the board selection is null', async () => {
    const wrapper = mount(ProjectPage, {
      props: { projects: [project], selectedProjectId: 'proj-1' },
    })
    const select = wrapper.get('[data-field="project-switch"]')
    expect((select.element as HTMLSelectElement).value).toBe('proj-1')
    const placeholder = wrapper.get('option[value=""]')
    expect(placeholder.text()).toBe('选择项目')
    expect(placeholder.attributes('disabled')).toBeDefined()

    // The watcher returns to list mode on a null selection, so the ??
    // branch (ProjectPage.vue:340) is exercised by the board render above;
    // clearing then removes the switch entirely.
    await wrapper.setProps({ selectedProjectId: null })
    await nextTick()
    expect(wrapper.find('[data-field="project-switch"]').exists()).toBe(false)
    expect(wrapper.get('.fd-project__title').text()).toBe('项目')
  })

  it('opens the new-task mode with title, prompt and acceptance only', async () => {
    const wrapper = mount(ProjectPage, {
      props: { projects: [project], selectedProjectId: 'proj-1' },
    })
    await wrapper.get('[data-field="new-task"]').trigger('click')
    expect(wrapper.emitted('new-task')).toEqual([[]])
    expect(wrapper.find('#fd-task-title').exists()).toBe(true)
    expect(wrapper.find('#fd-task-prompt').exists()).toBe(true)
    expect(wrapper.find('#fd-task-acceptance').exists()).toBe(true)
    expect(wrapper.find('#fd-task-criteria').exists()).toBe(false)
    expect(wrapper.text()).not.toContain('设备和 agent 范围由项目配置决定。')
    expect(wrapper.text()).not.toContain('不编进度百分比')
  })

  it('returns from the new-task form to the board when a project is selected', async () => {
    const wrapper = mount(ProjectPage, {
      props: { projects: [project], selectedProjectId: 'proj-1' },
    })
    await wrapper.get('[data-field="new-task"]').trigger('click')
    const back = wrapper.findAll('button').find((button) => button.text() === '返回')
    expect(back).toBeDefined()
    await back?.trigger('click')
    expect(newTaskField(wrapper).exists()).toBe(false)
    expect(wrapper.findAll('[data-state-column]')).toHaveLength(5)
  })

  it('shows error and loading states inside both creation forms', async () => {
    const projectForm = mount(ProjectPage, { props: { error: '读取项目失败' } })
    await projectForm.get('[data-field="new-project"]').trigger('click')
    expect(projectForm.get('[data-field="project-error"]').text()).toBe('读取项目失败')
    await projectForm.setProps({ error: undefined, loading: true })
    expect(projectForm.get('[data-state="project-loading"]').text()).toBe('正在读取项目…')

    const taskForm = mount(ProjectPage, {
      props: { projects: [project], selectedProjectId: 'proj-1', error: '创建任务失败' },
    })
    await taskForm.get('[data-field="new-task"]').trigger('click')
    expect(taskForm.get('[data-field="task-error"]').text()).toBe('创建任务失败')
    await taskForm.setProps({ error: undefined, loading: true })
    expect(taskForm.get('[data-state="task-loading"]').text()).toBe('正在创建任务…')
  })

  it('uses an empty project-switch value when the selected project is nullish', async () => {
    const wrapper = mount(ProjectPage, {
      props: { projects: [project], selectedProjectId: undefined as unknown as null },
    })
    // Reach board mode through the real prop path: selecting a project
    // switches to the board, then clearing leaves the switch bound to ''.
    await wrapper.setProps({ selectedProjectId: 'proj-1' })
    await nextTick()
    expect((wrapper.get('[data-field="project-switch"]').element as HTMLSelectElement).value).toBe('proj-1')
    await wrapper.setProps({ selectedProjectId: undefined as unknown as null })
    await nextTick()
    expect(wrapper.find('[data-field="project-switch"]').exists()).toBe(false)
    // An unknown id has no matching project: the switch stays mounted and
    // the header title falls back to the generic '项目'.
    await wrapper.setProps({ selectedProjectId: 'proj-missing' })
    await nextTick()
    expect(wrapper.find('[data-field="project-switch"]').exists()).toBe(true)
    expect(wrapper.get('.fd-project__title').text()).toBe('项目')
    // submitTask returns to board unconditionally, so a selection cleared
    // while composing lands on a board whose switch binds '' with no
    // archive button (v-if on selectedProjectId).
    await wrapper.setProps({ selectedProjectId: 'proj-1' })
    await nextTick()
    await wrapper.get('[data-field="new-task"]').trigger('click')
    await wrapper.setProps({ selectedProjectId: null })
    await wrapper.get('#fd-task-title').setValue('新任务')
    await wrapper.get('#fd-task-prompt').setValue('归档本月账单')
    await wrapper.get('#fd-task-acceptance').setValue('完成归档')
    await newTaskField(wrapper).trigger('submit')
    await nextTick()
    expect((wrapper.get('[data-field="project-switch"]').element as HTMLSelectElement).value).toBe('')
    expect(wrapper.find('[data-field="archive-project"]').exists()).toBe(false)
  })

  it('emits select-project from a real change on the project switch', async () => {
    const switchable = { ...project, project_id: 'proj-2', name: '另一项目' }
    const wrapper = mount(ProjectPage, {
      props: { projects: [project, switchable], selectedProjectId: 'proj-1' },
    })
    const select = wrapper.get('[data-field="project-switch"]')
    ;(select.element as HTMLSelectElement).value = 'proj-2'
    await select.trigger('change')
    expect(wrapper.emitted('select-project')).toEqual([['proj-2']])
    // The empty option (all-projects placeholder) must not emit.
    ;(select.element as HTMLSelectElement).value = ''
    await select.trigger('change')
    expect(wrapper.emitted('select-project')).toEqual([['proj-2']])
  })

  it('creates a task with one human-readable acceptance description', async () => {
    const wrapper = mount(ProjectPage, {
      props: { projects: [project], selectedProjectId: 'proj-1' },
    })
    await wrapper.get('[data-field="new-task"]').trigger('click')
    await wrapper.get('#fd-task-title').setValue('新任务')
    await wrapper.get('#fd-task-prompt').setValue('归档本月账单')
    await wrapper.get('#fd-task-acceptance').setValue('完成归档')
    await newTaskField(wrapper).trigger('submit')
    expect(wrapper.emitted('create-task')).toEqual([[{
      title: '新任务', prompt: '归档本月账单', done_when_description: '完成归档',
    }]])
  })

  it('does not create a task with a blank required field', async () => {
    const wrapper = mount(ProjectPage, {
      props: { projects: [project], selectedProjectId: 'proj-1' },
    })
    await wrapper.get('[data-field="new-task"]').trigger('click')
    await newTaskField(wrapper).trigger('submit')
    expect(wrapper.emitted('create-task')).toBeUndefined()
  })

  it('renders device/agent multi-selects and forwards checked allow-lists', async () => {
    const device = {
      node_id: 'node-a', fingerprint: 'sha256:aa', display_name: '书房机',
      status: 'online' as const, last_heartbeat: '2026-12-15T00:00:00Z',
      created_at: '2026-12-01T00:00:00Z',
    }
    const agent = {
      scan_id: 'scan-1', node_id: 'node-a', agent_id: 'dsh', state: 'ready' as const,
      capabilities: ['chat'], note: null, detected_bin: 'dsh', is_custom: false,
      scanned_at: '2026-12-15T00:00:00Z',
    }
    const wrapper = mount(ProjectPage, {
      props: {
        projects: [project], selectedProjectId: 'proj-1',
        bindings: [binding, { ...binding, binding_id: 'bind-2', node_id: 'node-b' }],
        devices: [device],
        agents: [agent],
      },
    })
    await wrapper.get('[data-field="new-task"]').trigger('click')
    // Bound devices render with name + online/offline marks; node-b has no
    // live device row, so it reads as offline.
    expect(wrapper.find('[data-field="task-node-node-a"]').exists()).toBe(true)
    expect(wrapper.text()).toContain('书房机（在线）')
    expect(wrapper.text()).toContain('node-b（离线）')
    expect(wrapper.find('[data-field="task-agent-dsh"]').exists()).toBe(true)
    // The empty-selection consequence is spelled out, never silent.
    expect(wrapper.text()).toContain('不选设备或 agent 时不发送白名单，派发将按默认规则报错提示')

    await wrapper.get('#fd-task-title').setValue('新任务')
    await wrapper.get('#fd-task-prompt').setValue('归档本月账单')
    await wrapper.get('#fd-task-acceptance').setValue('完成归档')
    await wrapper.get('[data-field="task-node-node-a"]').setValue(true)
    await wrapper.get('[data-field="task-agent-dsh"]').setValue(true)
    await newTaskField(wrapper).trigger('submit')
    expect(wrapper.emitted('create-task')).toEqual([[{
      title: '新任务', prompt: '归档本月账单', done_when_description: '完成归档',
      allowed_node_ids: ['node-a'], allowed_agent_ids: ['dsh'],
    }]])
  })

  it('omits allow-lists entirely when nothing is checked', async () => {
    const wrapper = mount(ProjectPage, {
      props: {
        projects: [project], selectedProjectId: 'proj-1',
        bindings: [binding],
      },
    })
    await wrapper.get('[data-field="new-task"]').trigger('click')
    await wrapper.get('#fd-task-title').setValue('新任务')
    await wrapper.get('#fd-task-prompt').setValue('归档本月账单')
    await wrapper.get('#fd-task-acceptance').setValue('完成归档')
    // No agents prop: the agent fieldset shows its empty hint.
    expect(wrapper.text()).toContain('尚未扫描到 agent')
    await newTaskField(wrapper).trigger('submit')
    const payload = (wrapper.emitted('create-task')?.[0]?.[0] ?? {}) as Record<string, unknown>
    expect(payload).toEqual({
      title: '新任务', prompt: '归档本月账单', done_when_description: '完成归档',
    })
    expect('allowed_node_ids' in payload).toBe(false)
    expect('allowed_agent_ids' in payload).toBe(false)
  })

  it('forwards board assign, retry and task-detail actions without changing open-task semantics', async () => {
    const wrapper = mount(ProjectPage, {
      props: {
        projects: [project],
        selectedProjectId: 'proj-1',
        tasks: [task, { ...task, task_id: 'task-2', state: 'failed' }],
        executions: [execution],
      },
    })
    await wrapper.get('[data-assign="task-1"]').trigger('click')
    await wrapper.get('[data-retry="task-2"]').trigger('click')
    await wrapper.get('[data-open-task="task-1"]').trigger('click')
    expect(wrapper.emitted('assign')).toEqual([['task-1']])
    expect(wrapper.emitted('retry')).toEqual([['task-2']])
    expect(wrapper.emitted('open-task-detail')).toEqual([['task-1']])
    expect(wrapper.emitted('open-task')).toBeUndefined()
  })

  it('emits close-task-detail from both the drawer close control and its backdrop', async () => {
    const props = {
      projects: [project],
      selectedProjectId: 'proj-1',
      tasks: [task],
      selectedTaskId: 'task-1',
    }
    const viaButton = mount(ProjectPage, { props, slots: { detail: '<p>任务详情内容</p>' } })
    expect(viaButton.get('[data-field="task-detail-region"]').text()).toContain('任务详情内容')
    await viaButton.get('[data-action="close-task-detail"]').trigger('click')
    expect(viaButton.emitted('close-task-detail')).toEqual([[]])
    viaButton.unmount()

    const viaBackdrop = mount(ProjectPage, { props, slots: { detail: '<p>任务详情内容</p>' } })
    await viaBackdrop.get('[data-field="task-detail-region"]').trigger('click')
    expect(viaBackdrop.emitted('close-task-detail')).toEqual([[]])
    viaBackdrop.unmount()

    const viaEscape = mount(ProjectPage, { props, slots: { detail: '<p>任务详情内容</p>' } })
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
    await nextTick()
    expect(viaEscape.emitted('close-task-detail')).toEqual([[]])
    viaEscape.unmount()
  })

  it('reserves drawer width on the page only while the detail drawer is open (FD-12)', async () => {
    const props = {
      projects: [project],
      selectedProjectId: 'proj-1',
      tasks: [task],
      selectedTaskId: 'task-1',
    }
    // Open: the root carries the compensation class, so the board's trailing
    // columns are shifted left of the fixed drawer instead of covered by it.
    const open = mount(ProjectPage, { props, slots: { detail: '<p>任务详情内容</p>' } })
    expect(open.classes()).toContain('fd-project--drawer-open')
    expect(open.get('[data-field="task-detail-region"]').classes()).toContain('fd-task-drawer-backdrop')
    open.unmount()

    // Closed: no reservation, and the drawer markup is gone.
    const closed = mount(ProjectPage, {
      props: { ...props, selectedTaskId: null },
      slots: { detail: '<p>任务详情内容</p>' },
    })
    expect(closed.classes()).not.toContain('fd-project--drawer-open')
    expect(closed.find('[data-field="task-detail-region"]').exists()).toBe(false)
    closed.unmount()

    // A slot without a selected task must not reserve space either.
    const noSlot = mount(ProjectPage, { props })
    expect(noSlot.classes()).not.toContain('fd-project--drawer-open')
    noSlot.unmount()
  })

  it('switches to board mode when a project is selected from outside', async () => {
    const wrapper = mount(ProjectPage, { props: { projects: [project], selectedProjectId: null } })
    expect(wrapper.find('[data-state-column]').exists()).toBe(false)
    await wrapper.setProps({ selectedProjectId: 'proj-1' })
    await nextTick()
    expect(wrapper.findAll('[data-state-column]')).toHaveLength(5)
  })

  it('forwards demote from the board as demote-task', async () => {
    const wrapper = mount(ProjectPage, {
      props: { projects: [project], selectedProjectId: 'proj-1', tasks: [task] },
    })
    await wrapper.get('[data-demote="task-1"]').trigger('click')
    expect(wrapper.emitted('demote-task')).toEqual([['task-1']])
  })

  it('shows loading and error states mutually exclusively', () => {
    const loading = mount(ProjectPage, { props: { loading: true } })
    expect(loading.get('[data-state="project-loading"]').text()).toBe('正在读取项目…')

    const failed = mount(ProjectPage, { props: { error: '读取失败' } })
    expect(failed.get('[data-field="project-error"]').text()).toBe('读取失败')
    expect(failed.find('[data-state="project-loading"]').exists()).toBe(false)
  })
})

describe('ProjectPage code area', () => {
  it('hides the code area when has_code is false', () => {
    const wrapper = mount(ProjectPage, {
      props: { projects: [project], selectedProjectId: 'proj-1', tasks: [task], repo },
    })
    expect(wrapper.find('[data-group="code-area"]').exists()).toBe(false)
  })

  it('offers repo creation when the code area is on and no repo exists', async () => {
    const wrapper = mount(ProjectPage, {
      props: { projects: [codeProject], selectedProjectId: 'proj-1', tasks: [task] },
    })
    expect(wrapper.get('[data-group="code-area"]').text()).toContain('还没有仓库。')
    await wrapper.get('[data-action="create-repo"]').trigger('click')
    expect(wrapper.emitted('create-repo')).toEqual([[]])
  })

  it('renders repo, diverged remote, credential summary and outbox hints', () => {
    const wrapper = mount(ProjectPage, {
      props: {
        projects: [codeProject],
        selectedProjectId: 'proj-1',
        tasks: [task],
        repo,
        remotes: [remote],
        credentials: [credential],
        outbox: [outboxEntry],
      },
    })
    const area = wrapper.get('[data-group="code-area"]')
    expect(area.get('[data-field="repo-storage-path"]').text()).toBe('/data/repos/repo-1')
    expect(area.get('[data-field="repo-default-branch"]').text()).toBe('main')
    expect(area.get('[data-remote-id="remote-1"]').text()).toContain('origin')
    expect(area.get('[data-remote-id="remote-1"]').text()).toContain('git@example.com:acme/widgets.git')
    expect(area.get('[data-remote-id="remote-1"]').text()).toContain('已分叉')
    expect(area.get('[data-credential-id="cred-1"]').text()).toContain('token · acme-bot · 指纹 ab12cd')
    expect(area.text()).not.toContain('s3cret')
    expect(area.get('[data-outbox-id="outbox-1"]').text()).toContain('sync_remote')
    expect(area.get('[data-outbox-id="outbox-1"]').text()).toContain('失败：git fetch 失败')
    expect(
      area.find('[data-field="remote-suggestion"]').exists(),
      'a diverged row without a Hub suggestion renders no command',
    ).toBe(false)
  })

  it('renders the Hub merge command for a diverged remote that carries one', () => {
    const suggestion = 'git fetch origin && git merge origin/main'
    const wrapper = mount(ProjectPage, {
      props: {
        projects: [codeProject],
        selectedProjectId: 'proj-1',
        repo,
        remotes: [{ ...remote, suggestion }],
      },
    })
    expect(wrapper.get('[data-field="remote-suggestion"]').text()).toBe(suggestion)
  })

  it('emits delete-credential when the credential delete button is clicked', async () => {
    const wrapper = mount(ProjectPage, {
      props: {
        projects: [codeProject],
        selectedProjectId: 'proj-1',
        tasks: [task],
        repo,
        credentials: [credential],
      },
    })
    await wrapper.get('[data-action="delete-credential-cred-1"]').trigger('click')
    expect(wrapper.emitted('delete-credential')).toEqual([['cred-1']])
  })

  it('offers retry only for a failed outbox entry and emits retry-outbox', async () => {
    const wrapper = mount(ProjectPage, {
      props: {
        projects: [codeProject],
        selectedProjectId: 'proj-1',
        tasks: [task],
        repo,
        outbox: [outboxEntry],
      },
    })
    expect(wrapper.find('[data-action="retry-outbox-outbox-1"]').exists()).toBe(true)
    await wrapper.get('[data-action="retry-outbox-outbox-1"]').trigger('click')
    expect(wrapper.emitted('retry-outbox')).toEqual([['outbox-1']])

    const pending = mount(ProjectPage, {
      props: {
        projects: [codeProject],
        selectedProjectId: 'proj-1',
        tasks: [task],
        repo,
        outbox: [{ ...outboxEntry, state: 'pending' }],
      },
    })
    expect(pending.find('[data-action="retry-outbox-outbox-1"]').exists()).toBe(false)
  })

  it('shows code-area error and feedback lines', () => {
    const wrapper = mount(ProjectPage, {
      props: {
        projects: [codeProject],
        selectedProjectId: 'proj-1',
        tasks: [task],
        repo,
        codeAreaError: '读取代码区失败',
        codeAreaFeedback: '已排队（outbox-1 · pending）',
      },
    })
    expect(wrapper.get('[data-field="code-area-error"]').text()).toBe('读取代码区失败')
    expect(wrapper.get('[data-field="code-area-feedback"]').text()).toContain('已排队（outbox-1 · pending）')
  })

  it('shows empty states for remotes and outbox', () => {
    const wrapper = mount(ProjectPage, {
      props: { projects: [codeProject], selectedProjectId: 'proj-1', tasks: [task], repo },
    })
    expect(wrapper.get('[data-group="remotes"]').text()).toContain('还没有远端。')
    expect(wrapper.get('[data-group="outbox"]').text()).toContain('队列为空。')
  })

  it('submits a trimmed credential without the username when blank', async () => {
    const wrapper = mount(ProjectPage, {
      props: { projects: [codeProject], selectedProjectId: 'proj-1', tasks: [task], repo },
    })
    await wrapper.get('#fd-credential-kind').setValue('token')
    const secret = wrapper.get('#fd-credential-secret')
    ;(secret.element as HTMLInputElement).value = 's3cret'
    await secret.trigger('input')
    await wrapper.get('[data-field="create-credential"]').trigger('submit')
    expect(wrapper.emitted('create-credential')).toEqual([[{ kind: 'token', username: null, secret: 's3cret' }]])

    const second = mount(ProjectPage, {
      props: { projects: [codeProject], selectedProjectId: 'proj-1', tasks: [task], repo },
    })
    await second.get('#fd-credential-kind').setValue('basic')
    const username = second.get('#fd-credential-username')
    ;(username.element as HTMLInputElement).value = '  acme-bot  '
    await username.trigger('input')
    const secret2 = second.get('#fd-credential-secret')
    ;(secret2.element as HTMLInputElement).value = 's3cret'
    await secret2.trigger('input')
    await second.get('[data-field="create-credential"]').trigger('submit')
    expect(second.emitted('create-credential')).toEqual([[{ kind: 'basic', username: 'acme-bot', secret: 's3cret' }]])
  })

  it('blocks a credential submit while kind or secret is missing', async () => {
    const wrapper = mount(ProjectPage, {
      props: { projects: [codeProject], selectedProjectId: 'proj-1', tasks: [task], repo },
    })
    const submit = wrapper.get('[data-field="create-credential"]').get('button[type="submit"]')
    expect((submit.element as HTMLButtonElement).disabled).toBe(true)
    await wrapper.get('#fd-credential-kind').setValue('token')
    expect((submit.element as HTMLButtonElement).disabled).toBe(true)
    const secret = wrapper.get('#fd-credential-secret')
    ;(secret.element as HTMLInputElement).value = 's3cret'
    await secret.trigger('input')
    expect((submit.element as HTMLButtonElement).disabled).toBe(false)
    await wrapper.get('[data-field="create-credential"]').trigger('submit')
    expect(wrapper.emitted('create-credential')).toEqual([[{ kind: 'token', username: null, secret: 's3cret' }]])
  })

  it('ignores a credential or remote submit triggered before the guards pass', async () => {
    const wrapper = mount(ProjectPage, {
      props: { projects: [codeProject], selectedProjectId: 'proj-1', tasks: [task], repo },
    })
    await wrapper.get('[data-field="create-credential"]').trigger('submit')
    expect(wrapper.emitted('create-credential')).toBeUndefined()
    await wrapper.get('[data-field="create-remote"]').trigger('submit')
    expect(wrapper.emitted('create-remote')).toBeUndefined()
  })

  it('submits a remote bound to the picked credential and blocks until picked', async () => {
    const wrapper = mount(ProjectPage, {
      props: {
        projects: [codeProject],
        selectedProjectId: 'proj-1',
        tasks: [task],
        repo,
        credentials: [credential],
      },
    })
    const submit = wrapper.get('[data-field="create-remote"]').get('button[type="submit"]')
    expect((submit.element as HTMLButtonElement).disabled).toBe(true)
    const nameInput = wrapper.get('#fd-remote-name')
    ;(nameInput.element as HTMLInputElement).value = '  origin  '
    await nameInput.trigger('input')
    const urlInput = wrapper.get('#fd-remote-url')
    ;(urlInput.element as HTMLInputElement).value = '  git@example.com:acme/widgets.git  '
    await urlInput.trigger('input')
    await wrapper.get('#fd-remote-policy').setValue('push_pull')
    expect((submit.element as HTMLButtonElement).disabled).toBe(true)
    await wrapper.get('#fd-remote-credential').setValue('cred-1')
    expect((submit.element as HTMLButtonElement).disabled).toBe(false)
    await wrapper.get('[data-field="create-remote"]').trigger('submit')
    expect(wrapper.emitted('create-remote')).toEqual([[{
      name: 'origin',
      url: 'git@example.com:acme/widgets.git',
      policy: 'push_pull',
      is_push_default: false,
      is_pull_default: true,
      credential_ids: ['cred-1'],
    }]])
  })
})
