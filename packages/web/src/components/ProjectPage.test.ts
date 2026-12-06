import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import ProjectPage from './ProjectPage.vue'

const project = {
  project_id: 'proj-1',
  name: '资料整理',
  shape: 'center',
  status: 'active',
  created_at: 1,
  archived_at: null,
}
const archived = { ...project, project_id: 'proj-2', name: '旧项目', status: 'archived' }
const binding = {
  binding_id: 'bind-1', project_id: 'proj-1', node_id: 'node-a', root_path: '/srv/project', created_at: 1,
}

describe('ProjectPage', () => {
  it('creates a trimmed project and resets the form', async () => {
    const wrapper = mount(ProjectPage)
    const name = wrapper.get('#fd-project-name')
    ;(name.element as HTMLInputElement).value = '  新项目  '
    await name.trigger('input')
    await wrapper.get('#fd-project-shape').setValue('mirror')
    await wrapper.get('[data-field="create-project"]').trigger('submit')

    expect(wrapper.emitted('create-project')).toEqual([[{ name: '新项目', shape: 'mirror' }]])
    expect((wrapper.get('#fd-project-name').element as HTMLInputElement).value).toBe('')
    expect((wrapper.get('#fd-project-shape').element as HTMLSelectElement).value).toBe('center')
  })

  it('does not create a blank project', async () => {
    const wrapper = mount(ProjectPage)
    await wrapper.get('[data-field="create-project"]').trigger('submit')
    expect(wrapper.emitted('create-project')).toBeUndefined()
  })

  it('shows active projects with bindings, archived projects and an empty hint', () => {
    const empty = mount(ProjectPage)
    expect(empty.text()).toContain('还没有项目')
    expect(empty.find('[data-group="archived-projects"]').exists()).toBe(false)

    const wrapper = mount(ProjectPage, {
      props: { projects: [project, archived], bindings: [binding] },
    })
    expect(wrapper.get('[data-project-id="proj-1"]').text()).toContain('中心式')
    expect(wrapper.get('[data-project-id="proj-1"]').text()).toContain('node-a → /srv/project')
    expect(wrapper.get('[data-group="archived-projects"]').text()).toContain('旧项目')
  })

  it('shows unbound projects without a binding row', () => {
    const wrapper = mount(ProjectPage, { props: { projects: [project] } })
    expect(wrapper.get('[data-project-id="proj-1"]').text()).toContain('尚未绑定设备')
  })

  it('opens the task board for the chosen project', async () => {
    const wrapper = mount(ProjectPage, { props: { projects: [project] } })
    await wrapper.get('[data-open-task="proj-1"]').trigger('click')
    expect(wrapper.emitted('open-task')).toEqual([['proj-1']])
  })

  it('shows loading and error states mutually exclusively', () => {
    const loading = mount(ProjectPage, { props: { loading: true } })
    expect(loading.get('[data-state="project-loading"]').text()).toBe('正在读取项目…')
    expect((loading.get('.fd-project__submit').element as HTMLButtonElement).disabled).toBe(true)

    const failed = mount(ProjectPage, { props: { error: '读取失败' } })
    expect(failed.get('[data-field="project-error"]').text()).toBe('读取失败')
    expect(failed.find('[data-state="project-loading"]').exists()).toBe(false)
  })
})
