import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type {
  ProfileRequest,
  ProfileView,
  ProjectView,
  ResourceCreate,
  ResourceKind,
  ResourceView,
} from '../api'
import SettingsPage from './SettingsPage.vue'
import { PROJECT_STATUS_ARCHIVED } from '../stage1-state'

vi.mock('../api', async () => {
  const actual = (await vi.importActual('../api')) as Record<string, unknown>
  return {
    ...actual,
    createProfile: vi.fn(),
    createResource: vi.fn(),
    deleteProfile: vi.fn(),
    deleteResource: vi.fn(),
    fetchProjects: vi.fn(),
    fetchResources: vi.fn(),
    fetchProfiles: vi.fn(),
    updateProfile: vi.fn(),
    updateResource: vi.fn(),
  }
})

const api = await import('../api')
const createProfile = vi.mocked(api.createProfile)
const createResource = vi.mocked(api.createResource)
const deleteProfile = vi.mocked(api.deleteProfile)
const deleteResource = vi.mocked(api.deleteResource)
const fetchProjects = vi.mocked(api.fetchProjects)
const fetchResources = vi.mocked(api.fetchResources)
const fetchProfiles = vi.mocked(api.fetchProfiles)
const updateProfile = vi.mocked(api.updateProfile)
const updateResource = vi.mocked(api.updateResource)

const mounted: VueWrapper[] = []

function project(id: string, name: string, archived = false): ProjectView {
  return {
    project_id: id,
    name,
    has_code: false,
    status: archived ? PROJECT_STATUS_ARCHIVED : 'active',
    archived_at: archived ? 9 : null,
    created_at: 1,
  }
}

function provider(id: string, name: string): ResourceView {
  return {
    kind: 'provider',
    view: {
      provider_id: id,
      name,
      kind: 'openai',
      base_url: 'https://api.example.com',
      default_model: 'gpt-5',
      credential: { fingerprint: 'sha256:provider' },
    },
  }
}

function mcp(id: string): ResourceView {
  return {
    kind: 'mcp',
    view: {
      mcp_id: id,
      name: '文件系统',
      transport: 'stdio',
      command: 'mcp-fs',
      args_json: null,
      url: null,
      env_json: null,
      credential: null,
    },
  }
}

function skill(id: string): ResourceView {
  return {
    kind: 'skill',
    view: {
      skill_id: id,
      name: '写作',
      description: '改写文档',
      files_json: '["SKILL.md"]',
      builtin: true,
      credential: null,
    },
  }
}

function config(id: string): ResourceView {
  return {
    kind: 'config',
    view: {
      config_id: id,
      agent_kind: 'dsh',
      format: 'json',
      body: '{}',
      credential: null,
    },
  }
}

function profile(id: string, projectId: string): ProfileView {
  return {
    profile_id: id,
    project_id: projectId,
    name: '默认',
    agent_id: 'dsh',
    provider_id: 'prov-1',
    config_id: null,
    pre_actions_json: null,
    mcp_ids: ['mcp-1'],
    skill_ids: ['skill-1', 'skill-2'],
    created_at: 1,
    updated_at: 2,
  }
}

function mountPage(section: 'device' | 'agent' | 'library' = 'device'): VueWrapper {
  const wrapper = mount(SettingsPage, { props: { section } })
  mounted.push(wrapper)
  return wrapper
}

beforeEach(() => {
  createProfile.mockReset()
  createResource.mockReset()
  deleteProfile.mockReset()
  deleteResource.mockReset()
  fetchProjects.mockReset()
  fetchResources.mockReset()
  fetchProfiles.mockReset()
  updateProfile.mockReset()
  updateResource.mockReset()
  updateResource.mockImplementation(async (kind, _id, request) => createdView({ kind, request } as unknown as ResourceCreate))
  fetchProjects.mockResolvedValue([])
  fetchResources.mockResolvedValue([])
  fetchProfiles.mockResolvedValue([])
  createProfile.mockResolvedValue(profile('prof-new', 'proj-1'))
  createResource.mockImplementation(async (create: ResourceCreate) => createdView(create))
  deleteProfile.mockResolvedValue(undefined)
  deleteResource.mockResolvedValue(undefined)
  updateProfile.mockImplementation(async (_projectId: string, profileId: string, request: ProfileRequest) => ({
    ...profile(profileId, 'proj-1'),
    name: request.name,
  }))
})

afterEach(() => {
  while (mounted.length > 0) {
    mounted.pop()?.unmount()
  }
})

describe('SettingsPage sections', () => {
  it('renders all three section entries and the default device section', () => {
    const wrapper = mountPage()
    expect(wrapper.findAll('.fd-settings__tab').map((tab) => tab.attributes('id'))).toEqual([
      'fd-settings-device', 'fd-settings-agent', 'fd-settings-library',
    ])
    expect(wrapper.find('.fd-page__title').exists()).toBe(false)
    expect(wrapper.get('#fd-settings-device').attributes('aria-current')).toBe('true')
    expect(wrapper.find('[data-state="settings-device"]').exists()).toBe(true)
    expect(wrapper.find('[data-field="settings-permission-entry"]').exists()).toBe(false)
    expect(fetchResources).not.toHaveBeenCalled()
    expect(fetchProjects).not.toHaveBeenCalled()
  })

  it('emits change-section and reflects the section prop', async () => {
    const wrapper = mountPage()
    await wrapper.get('#fd-settings-agent').trigger('click')
    expect(wrapper.emitted('change-section')).toEqual([['agent']])

    await wrapper.setProps({ section: 'agent' })
    expect(wrapper.get('#fd-settings-agent').attributes('aria-current')).toBe('true')
    expect(wrapper.find('[data-state="settings-agent"]').exists()).toBe(true)
    expect(wrapper.find('[data-field="settings-permission-entry"]').exists()).toBe(false)
  })

  it('honours the agent section on first render', () => {
    const wrapper = mountPage('agent')
    expect(wrapper.find('[data-state="settings-agent"]').exists()).toBe(true)
    expect(fetchResources).not.toHaveBeenCalled()
  })

  it('keeps the library content in a default slot', () => {
    const wrapper = mount(SettingsPage, {
      props: { section: 'library' },
      slots: { library: '<p>自定义资源区</p>' },
    })
    mounted.push(wrapper)
    expect(wrapper.get('[data-state="settings-library"]').text()).toContain('收起资源库')
    expect(wrapper.get('[data-state="settings-library"]').text()).toContain('自定义资源区')
    expect(wrapper.find('.fd-settings__resource-card').exists()).toBe(false)
  })
})

describe('SettingsPage resource library', () => {
  it('loads provider/MCP/skill/config and renders metrics plus the resource table', async () => {
    fetchResources.mockImplementation(async (kind) => {
      if (kind === 'provider') return [provider('prov-1', '主模型')]
      if (kind === 'mcp') return [mcp('mcp-1')]
      if (kind === 'skill') return [skill('skill-1')]
      return [config('cfg-1')]
    })
    const wrapper = mountPage('library')
    await flushPromises()

    expect(fetchResources.mock.calls.map((call) => call[0])).toEqual(['provider', 'mcp', 'skill', 'config'])
    const metrics = wrapper.findAll('.fd-settings__metric-value').map((value) => value.text())
    expect(metrics).toEqual(['1', '1', '1', '1'])
    expect(wrapper.findAll('tbody tr[data-resource-id]').map((row) => row.attributes('data-resource-id'))).toEqual([
      'prov-1', 'mcp-1', 'skill-1', 'cfg-1',
    ])
    const rows = wrapper.findAll('tbody tr')
    expect(rows[0]?.text()).toContain('openai · https://api.example.com')
    expect(rows[0]?.text()).toContain('sha256:provider')
    expect(rows[1]?.text()).toContain('stdio · mcp-fs')
    expect(rows[1]?.text()).toContain('—')
    expect(rows[2]?.text()).toContain('改写文档')
    expect(rows[3]?.text()).toContain('json · dsh')
    expect(wrapper.text()).not.toContain('资源库将在下一阶段提供')
  })

  it('shows an error without a fabricated resource list and does not refetch on rerender', async () => {
    fetchResources.mockRejectedValue(new Error('读取资源库失败'))
    const wrapper = mountPage('library')
    await flushPromises()
    expect(wrapper.get('[role="alert"]').text()).toContain('读取资源库失败：读取资源库失败')
    expect(wrapper.find('[data-resource-id]').exists()).toBe(false)
    expect(fetchResources).toHaveBeenCalledTimes(4)

    await wrapper.setProps({ section: 'library' })
    await wrapper.get('#fd-settings-library').trigger('click')
    await flushPromises()
    expect(fetchResources).toHaveBeenCalledTimes(4)
  })

  it('uses a fallback error when the rejection has no message', async () => {
    fetchResources.mockRejectedValue('boom')
    const wrapper = mountPage('library')
    await flushPromises()
    expect(wrapper.get('[role="alert"]').text()).toContain('读取资源库失败：读取资源库失败')
  })

  it('shows an empty state when the library has no rows', async () => {
    const wrapper = mountPage('library')
    await flushPromises()
    expect(wrapper.text()).toContain('暂无资源')
  })

  it('renders a loading state while the library request is pending', async () => {
    let resolve: (rows: ResourceView[]) => void = () => undefined
    fetchResources.mockImplementation(
      () => new Promise<ResourceView[]>((done) => {
        resolve = done
      }),
    )
    const wrapper = mountPage('library')
    expect(wrapper.findAll('.fd-settings__resource-card .fd-empty').map((node) => node.text()))
      .toEqual(['加载中…'])
    resolve([])
    await flushPromises()
  })
})

describe('SettingsPage environment profiles', () => {
  it('loads active projects only and renders profile fields without progress percentages', async () => {
    fetchProjects.mockResolvedValue([
      project('proj-1', '书写'),
      project('proj-2', '归档项目', true),
    ])
    fetchProfiles.mockImplementation(async (projectId) => [
      profile('prof-1', projectId),
      { ...profile('prof-2', projectId), provider_id: null, config_id: null },
    ])
    const wrapper = mountPage('library')
    await flushPromises()

    expect(fetchProfiles.mock.calls).toEqual([['proj-1']])
    const rows = wrapper.findAll('tbody tr[data-profile-id]')
    expect(rows.map((row) => row.attributes('data-profile-id'))).toEqual(['prof-1', 'prof-2'])
    expect(rows[0]?.text()).toContain('书写')
    expect(rows[0]?.text()).toContain('默认')
    expect(rows[0]?.text()).toContain('已绑定')
    expect(rows[1]?.text()).toContain('未绑定')
    expect(rows[0]?.text()).toMatch(/2|1/)
    expect(wrapper.text()).not.toMatch(/\d+\s*%/)
  })

  it('keeps a project id when the project list cannot name it', async () => {
    // Profiles are fetched per active project. Supply an active project so the
    // request happens, but return a profile from another project so the
    // project-name fallback to the raw id is exercised.
    fetchProjects.mockResolvedValue([project('proj-1', '书写')])
    fetchProfiles.mockResolvedValue([profile('prof-1', 'proj-unknown')])
    const wrapper = mountPage('library')
    await flushPromises()
    expect(wrapper.get('[data-profile-id="prof-1"]').text()).toContain('proj-unknown')
  })

  it('shows an error without a profile list and does not refetch on rerender', async () => {
    fetchProjects.mockResolvedValue([project('proj-1', '书写')])
    fetchProfiles.mockRejectedValue(new Error('读取环境档失败'))
    const wrapper = mountPage('library')
    await flushPromises()
    expect(wrapper.get('[role="alert"]').text()).toContain('读取环境档失败：读取环境档失败')
    expect(wrapper.find('[data-profile-id]').exists()).toBe(false)
    expect(fetchProfiles).toHaveBeenCalledTimes(1)

    await wrapper.setProps({ section: 'library' })
    await wrapper.get('#fd-settings-library').trigger('click')
    await flushPromises()
    expect(fetchProfiles).toHaveBeenCalledTimes(1)
  })

  it('uses a fallback profile error when the rejection has no message', async () => {
    fetchProjects.mockResolvedValue([project('proj-1', '书写')])
    fetchProfiles.mockRejectedValue(42)
    const wrapper = mountPage('library')
    await flushPromises()
    expect(wrapper.get('[role="alert"]').text()).toContain('读取环境档失败：读取环境档失败')
  })

  it('shows an empty state when no projects or profiles exist', async () => {
    const wrapper = mountPage('library')
    await flushPromises()
    expect(wrapper.text()).toContain('暂无环境档')
  })

  it('shows a loading state while the profile request is pending', async () => {
    let resolve: (rows: ProjectView[]) => void = () => undefined
    fetchProjects.mockImplementation(
      () => new Promise<ProjectView[]>((done) => {
        resolve = done
      }),
    )
    const wrapper = mountPage('library')
    expect(wrapper.findAll('.fd-settings__profile-card .fd-empty').map((node) => node.text()))
      .toEqual(['加载中…'])
    resolve([])
    await flushPromises()
  })

  it('does not load library data while the library section is hidden', async () => {
    mountPage()
    await flushPromises()
    expect(fetchResources).not.toHaveBeenCalled()
    expect(fetchProjects).not.toHaveBeenCalled()
  })
})

function createdView(create: ResourceCreate): ResourceView {
  if (create.kind === 'provider') {
    return {
      kind: 'provider',
      view: {
        provider_id: 'prov-new',
        name: create.request.name,
        kind: create.request.kind,
        base_url: create.request.base_url,
        default_model: create.request.default_model ?? null,
        credential: create.request.secret === undefined ? null : { fingerprint: 'sha256:created' },
      },
    }
  }
  if (create.kind === 'mcp') {
    return {
      kind: 'mcp',
      view: {
        mcp_id: 'mcp-new',
        name: create.request.name,
        transport: create.request.transport,
        command: create.request.command ?? null,
        args_json: null,
        url: create.request.url ?? null,
        env_json: null,
        credential: null,
      },
    }
  }
  if (create.kind === 'skill') {
    return {
      kind: 'skill',
      view: {
        skill_id: 'skill-new',
        name: create.request.name,
        description: create.request.description,
        files_json: JSON.stringify(create.request.files_json),
        builtin: create.request.builtin,
        credential: null,
      },
    }
  }
  return {
    kind: 'config',
    view: {
      config_id: 'cfg-new',
      agent_kind: create.request.agent_kind,
      format: create.request.format,
      body: create.request.body,
      credential: null,
    },
  }
}

function setFields(wrapper: { get(selector: string): { setValue(value: string): unknown } }, values: Record<string, string>): void {
  for (const [field, value] of Object.entries(values)) {
    wrapper.get(`[data-field="${field}"]`).setValue(value)
  }
}

describe('SettingsPage library editing', () => {
  let liveResources: ResourceView[]
  let liveProfiles: ProfileView[]

  beforeEach(() => {
    liveResources = []
    liveProfiles = []
    fetchResources.mockImplementation(async (kind: ResourceKind) => liveResources.filter((row) => row.kind === kind))
    fetchProjects.mockResolvedValue([project('proj-1', '书写'), project('proj-2', '归档项目', true)])
    fetchProfiles.mockImplementation(async (projectId: string) => liveProfiles.filter((row) => row.project_id === projectId))
    createResource.mockImplementation(async (create: ResourceCreate) => {
      const view = createdView(create)
      liveResources.push(view)
      return view
    })
    deleteResource.mockImplementation(async (_kind: ResourceKind, id: string) => {
      liveResources = liveResources.filter((row) => {
        let rowId: string
        if (row.kind === 'provider') {
          rowId = row.view.provider_id
        } else if (row.kind === 'mcp') {
          rowId = row.view.mcp_id
        } else if (row.kind === 'skill') {
          rowId = row.view.skill_id
        } else {
          rowId = row.view.config_id
        }
        return rowId !== id
      })
    })
    createProfile.mockImplementation(async (projectId: string, request: ProfileRequest) => {
      const created: ProfileView = {
        ...profile('prof-new', projectId),
        name: request.name,
        agent_id: request.agent_id,
      }
      liveProfiles.push(created)
      return created
    })
    updateProfile.mockImplementation(async (_projectId: string, profileId: string, request: ProfileRequest) => {
      liveProfiles = liveProfiles.map((row) => row.profile_id === profileId ? { ...row, name: request.name } : row)
      return { ...profile(profileId, 'proj-1'), name: request.name }
    })
    deleteProfile.mockImplementation(async (_projectId: string, profileId: string) => {
      liveProfiles = liveProfiles.filter((row) => row.profile_id !== profileId)
    })
  })

  async function mountLibrary(): Promise<VueWrapper> {
    const wrapper = mountPage('library')
    await vi.waitFor(() => {
      expect(wrapper.findAll('.fd-settings__metric-value')).toHaveLength(4)
      expect(wrapper.get('.fd-settings__profile-card').find('table').exists()).toBe(true)
    })
    return wrapper
  }

  it('renders provider/mcp/skill counts and an empty resource table', async () => {
    const wrapper = await mountLibrary()
    expect(wrapper.findAll('.fd-settings__metric-value').map((node) => node.text())).toEqual(['0', '0', '0', '0'])
    expect(wrapper.findAll('[data-resource-id]')).toHaveLength(0)
    expect(wrapper.get('.fd-settings__resource-card').text()).toContain('暂无资源')
  })

  it('creates a provider resource with plaintext secret in the request and only a fingerprint in the list', async () => {
    const wrapper = await mountLibrary()
    await wrapper.get('[data-field="new-resource"]').trigger('click')
    const dialog = wrapper.get('[role="dialog"]')
    expect(dialog.findAll('[role="tab"]').map((tab) => tab.text())).toEqual(['provider', 'MCP', 'skill', 'config'])
    expect(dialog.get('[data-field="resource-kind-provider"]').attributes('aria-selected')).toBe('true')

    const secret = dialog.get<HTMLInputElement>('[data-field="resource-secret"]')
    expect(secret.element.type).toBe('password')
    setFields(dialog, {
      'resource-name': '新模型',
      'resource-provider-kind': 'openai',
      'resource-base-url': 'https://api.new.example.com',
      'resource-secret': 'sk-plaintext-123',
    })
    await dialog.get('[data-field="submit-resource"]').trigger('submit')

    await vi.waitFor(() => {
      expect(createResource).toHaveBeenCalledTimes(1)
      expect(wrapper.get('.fd-settings__resource-card').text()).toContain('新模型')
    })
    const create = createResource.mock.calls[0]?.[0]
    expect(create?.kind).toBe('provider')
    expect(create).toEqual({
      kind: 'provider',
      request: {
        name: '新模型',
        kind: 'openai',
        base_url: 'https://api.new.example.com',
        default_model: undefined,
        credential_name: undefined,
        secret: 'sk-plaintext-123',
      },
    })
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false)
    const row = wrapper.get('[data-resource-id="prov-new"]')
    expect(row.text()).toContain('新模型')
    expect(row.text()).toContain('sha256:created')
    expect(row.text()).not.toContain('sk-plaintext-123')
  })

  it('creates an MCP resource after switching to the MCP tab', async () => {
    const wrapper = await mountLibrary()
    await wrapper.get('[data-field="new-resource"]').trigger('click')
    let dialog = wrapper.get('[role="dialog"]')
    await dialog.get('[data-field="resource-kind-mcp"]').trigger('click')
    dialog = wrapper.get('[role="dialog"]')
    expect(dialog.get('[data-field="resource-kind-mcp"]').attributes('aria-selected')).toBe('true')
    setFields(dialog, {
      'resource-name': '新 MCP',
      'resource-transport': 'stdio',
      'resource-url': 'https://mcp.example.com',
    })
    await dialog.get('[data-field="submit-resource"]').trigger('submit')

    await vi.waitFor(() => expect(createResource).toHaveBeenCalledTimes(1))
    expect(createResource.mock.calls[0]?.[0]).toEqual({
      kind: 'mcp',
      request: {
        name: '新 MCP',
        transport: 'stdio',
        command: undefined,
        url: 'https://mcp.example.com',
        args_json: undefined,
        secret: undefined,
      },
    })
    expect(wrapper.get('[data-resource-id="mcp-new"]').text()).toContain('新 MCP')
  })

  it('deletes a resource only after a second confirmation click and refreshes the list', async () => {
    liveResources = [provider('prov-1', '主模型')]
    const wrapper = await mountLibrary()
    expect(wrapper.get('[data-resource-id="prov-1"]').text()).toContain('主模型')
    const firstClick = wrapper.get('[data-action="delete-resource"][data-resource-id="prov-1"]')
    await firstClick.trigger('click')
    const confirm = wrapper.get('[data-action="delete-resource"][data-resource-id="prov-1"]')
    expect(confirm.attributes('data-confirming')).toBe('true')
    expect(deleteResource).not.toHaveBeenCalled()
    expect(wrapper.get('[data-action="cancel-delete-resource"]').text()).toBe('取消')

    await confirm.trigger('click')
    await vi.waitFor(() => {
      expect(deleteResource).toHaveBeenCalledTimes(1)
      expect(wrapper.find('[data-resource-id="prov-1"]').exists()).toBe(false)
    })
    expect(deleteResource).toHaveBeenCalledWith('provider', 'prov-1')
    expect(wrapper.get('.fd-settings__resource-card').text()).toContain('暂无资源')
  })

  it('creates a profile for the selected active project and lists the new name', async () => {
    const wrapper = await mountLibrary()
    await wrapper.get('[data-field="new-profile"]').trigger('click')
    let dialog = wrapper.get('[role="dialog"]')
    expect(dialog.get('[data-field="profile-project"]').findAll('option').map((option) => option.attributes('value')))
      .toEqual(['', 'proj-1'])
    await dialog.get('[data-field="profile-project"]').setValue('proj-1')
    dialog = wrapper.get('[role="dialog"]')
    setFields(dialog, { 'profile-name': '新环境档', 'profile-agent-id': 'dsh' })
    await dialog.get('[data-field="submit-profile"]').trigger('submit')

    await vi.waitFor(() => expect(createProfile).toHaveBeenCalledTimes(1))
    expect(createProfile).toHaveBeenCalledWith('proj-1', {
      name: '新环境档',
      agent_id: 'dsh',
      provider_id: undefined,
      config_id: undefined,
      mcp_ids: [],
      skill_ids: [],
      pre_actions_json: undefined,
    })
    await vi.waitFor(() => expect(wrapper.get('.fd-settings__profile-card').text()).toContain('新环境档'))
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false)
  })

  it('prefills the profile edit dialog and updates the correct project and profile', async () => {
    liveProfiles = [profile('prof-1', 'proj-1')]
    const wrapper = await mountLibrary()
    await wrapper.get('[data-action="edit-profile"][data-profile-id="prof-1"]').trigger('click')
    let dialog = wrapper.get('[role="dialog"]')
    expect(dialog.get<HTMLInputElement>('[data-field="profile-name"]').element.value).toBe('默认')
    expect((dialog.get('[data-field="profile-project"]').element as HTMLSelectElement).disabled).toBe(true)
    await dialog.get('[data-field="profile-name"]').setValue('改名环境档')
    dialog = wrapper.get('[role="dialog"]')
    await dialog.get('[data-field="submit-profile"]').trigger('submit')

    await vi.waitFor(() => expect(updateProfile).toHaveBeenCalledTimes(1))
    expect(updateProfile).toHaveBeenCalledWith('proj-1', 'prof-1', {
      name: '改名环境档',
      agent_id: 'dsh',
      provider_id: 'prov-1',
      config_id: undefined,
      mcp_ids: ['mcp-1'],
      skill_ids: ['skill-1', 'skill-2'],
      pre_actions_json: undefined,
    })
    expect(createProfile).not.toHaveBeenCalled()
    await vi.waitFor(() => expect(wrapper.get('[data-profile-id="prof-1"]').text()).toContain('改名环境档'))
  })

  it('prefills an unbound provider as an empty select value', async () => {
    liveResources = [config('cfg-1')]
    liveProfiles = [{ ...profile('prof-1', 'proj-1'), provider_id: null, config_id: 'cfg-1' }]
    const wrapper = await mountLibrary()
    await wrapper.get('[data-action="edit-profile"][data-profile-id="prof-1"]').trigger('click')
    const dialog = wrapper.get('[role="dialog"]')
    expect((dialog.get('[data-field="profile-provider-id"]').element as HTMLSelectElement).value).toBe('')
    expect((dialog.get('[data-field="profile-config-id"]').element as HTMLSelectElement).value).toBe('cfg-1')
  })

  it('deletes a profile only after a second confirmation click', async () => {
    liveProfiles = [profile('prof-1', 'proj-1')]
    const wrapper = await mountLibrary()
    const firstClick = wrapper.get('[data-action="delete-profile"][data-profile-id="prof-1"]')
    await firstClick.trigger('click')
    const confirm = wrapper.get('[data-action="delete-profile"][data-profile-id="prof-1"]')
    expect(confirm.attributes('data-confirming')).toBe('true')
    expect(deleteProfile).not.toHaveBeenCalled()
    expect(wrapper.get('[data-action="cancel-delete-profile"]').text()).toBe('取消')

    await confirm.trigger('click')
    await vi.waitFor(() => {
      expect(deleteProfile).toHaveBeenCalledTimes(1)
      expect(wrapper.find('[data-profile-id="prof-1"]').exists()).toBe(false)
    })
    expect(deleteProfile).toHaveBeenCalledWith('proj-1', 'prof-1')
  })

  it('shows form errors and does not call the create APIs when required names are empty', async () => {
    const wrapper = await mountLibrary()
    await wrapper.get('[data-field="new-resource"]').trigger('click')
    let dialog = wrapper.get('[role="dialog"]')
    expect(dialog.find('[data-field="resource-form-error"]').exists()).toBe(false)
    await dialog.get('[data-field="submit-resource"]').trigger('submit')
    dialog = wrapper.get('[role="dialog"]')
    expect(dialog.get('[data-field="resource-form-error"]').text()).toBe('请填写名称')
    expect(createResource).not.toHaveBeenCalled()
    await dialog.get('[data-action="cancel-resource-drawer"]').trigger('click')

    await wrapper.get('[data-field="new-profile"]').trigger('click')
    dialog = wrapper.get('[role="dialog"]')
    await dialog.get('[data-field="profile-project"]').setValue('proj-1')
    dialog = wrapper.get('[role="dialog"]')
    await dialog.get('[data-field="submit-profile"]').trigger('submit')
    dialog = wrapper.get('[role="dialog"]')
    expect(dialog.get('[data-field="profile-form-error"]').text()).toBe('请填写名称')
    expect(createProfile).not.toHaveBeenCalled()
  })

  it('keeps the resource drawer and entered values when createResource rejects', async () => {
    createResource.mockRejectedValue(new Error('凭证校验失败'))
    const wrapper = await mountLibrary()
    await wrapper.get('[data-field="new-resource"]').trigger('click')
    let dialog = wrapper.get('[role="dialog"]')
    setFields(dialog, {
      'resource-name': '失败资源',
      'resource-provider-kind': 'openai',
      'resource-base-url': 'https://failed.example.com',
    })
    await dialog.get('[data-field="submit-resource"]').trigger('submit')

    await vi.waitFor(() => {
      expect(wrapper.get('[data-field="resource-form-error"]').text()).toBe('凭证校验失败')
    })
    dialog = wrapper.get('[role="dialog"]')
    expect(dialog.get<HTMLInputElement>('[data-field="resource-name"]').element.value).toBe('失败资源')
    expect(dialog.get<HTMLInputElement>('[data-field="resource-base-url"]').element.value).toBe('https://failed.example.com')
    expect(createResource).toHaveBeenCalledTimes(1)
  })

  it('validates provider fields and sends optional provider values', async () => {
    const wrapper = await mountLibrary()
    await wrapper.get('[data-field="new-resource"]').trigger('click')
    let dialog = wrapper.get('[role="dialog"]')
    setFields(dialog, { 'resource-name': '带可选项的模型' })
    await dialog.get('[data-field="submit-resource"]').trigger('submit')
    dialog = wrapper.get('[role="dialog"]')
    expect(dialog.get('[data-field="resource-form-error"]').text()).toBe('请填写 provider 类型（如 openai）')

    setFields(dialog, { 'resource-provider-kind': 'anthropic' })
    await dialog.get('[data-field="submit-resource"]').trigger('submit')
    dialog = wrapper.get('[role="dialog"]')
    expect(dialog.get('[data-field="resource-form-error"]').text()).toBe('请填写 base_url')

    setFields(dialog, {
      'resource-base-url': 'https://anthropic.example.com',
      'resource-default-model': 'claude',
      'resource-credential-name': '团队别名',
      'resource-secret': 'sk-provider-secret',
    })
    await dialog.get('[data-field="submit-resource"]').trigger('submit')
    await vi.waitFor(() => expect(createResource).toHaveBeenCalledTimes(1))
    expect(createResource.mock.calls[0]?.[0]).toEqual({
      kind: 'provider',
      request: {
        name: '带可选项的模型',
        kind: 'anthropic',
        base_url: 'https://anthropic.example.com',
        default_model: 'claude',
        credential_name: '团队别名',
        secret: 'sk-provider-secret',
      },
    })
  })

  it('validates MCP transport/JSON and sends its optional command, args and secret', async () => {
    const wrapper = await mountLibrary()
    await wrapper.get('[data-field="new-resource"]').trigger('click')
    let dialog = wrapper.get('[role="dialog"]')
    await dialog.get('[data-field="resource-kind-mcp"]').trigger('click')
    dialog = wrapper.get('[role="dialog"]')
    setFields(dialog, { 'resource-name': '本地 MCP' })
    await dialog.get('[data-field="submit-resource"]').trigger('submit')
    dialog = wrapper.get('[role="dialog"]')
    expect(dialog.get('[data-field="resource-form-error"]').text()).toBe('请填写 transport')

    setFields(dialog, {
      'resource-transport': 'stdio',
      'resource-args-json': '{oops',
    })
    await dialog.get('[data-field="submit-resource"]').trigger('submit')
    dialog = wrapper.get('[role="dialog"]')
    expect(dialog.get('[data-field="resource-form-error"]').text()).toBe('args_json不是合法 JSON')

    setFields(dialog, {
      'resource-command': 'mcp-local',
      'resource-args-json': '["--verbose"]',
      'resource-secret': 'mcp-secret',
    })
    await dialog.get('[data-field="submit-resource"]').trigger('submit')
    await vi.waitFor(() => expect(createResource).toHaveBeenCalledTimes(1))
    expect(createResource.mock.calls[0]?.[0]).toEqual({
      kind: 'mcp',
      request: {
        name: '本地 MCP',
        transport: 'stdio',
        command: 'mcp-local',
        url: undefined,
        args_json: ['--verbose'],
        secret: 'mcp-secret',
      },
    })
  })

  it('shows a dash when an MCP resource has neither URL nor command', async () => {
    fetchResources.mockImplementation(async (kind: ResourceKind) => {
      if (kind !== 'mcp') {
        return []
      }
      const row = mcp('mcp-empty')
      if (row.kind !== 'mcp') {
        return []
      }
      return [{ kind: 'mcp', view: { ...row.view, url: null, command: null } }]
    })
    const wrapper = await mountLibrary()
    expect(wrapper.get('[data-resource-id="mcp-empty"]').text()).toContain('stdio · —')
  })

  it('validates skill files and creates a builtin skill', async () => {
    const wrapper = await mountLibrary()
    await wrapper.get('[data-field="new-resource"]').trigger('click')
    let dialog = wrapper.get('[role="dialog"]')
    await dialog.get('[data-field="resource-kind-skill"]').trigger('click')
    dialog = wrapper.get('[role="dialog"]')
    setFields(dialog, { 'resource-name': '发布规范' })
    await dialog.get('[data-field="submit-resource"]').trigger('submit')
    dialog = wrapper.get('[role="dialog"]')
    expect(dialog.get('[data-field="resource-form-error"]').text()).toBe('请填写 description')

    setFields(dialog, { 'resource-description': '发布前检查清单' })
    await dialog.get('[data-field="submit-resource"]').trigger('submit')
    dialog = wrapper.get('[role="dialog"]')
    expect(dialog.get('[data-field="resource-form-error"]').text()).toBe('请填写files_json')

    setFields(dialog, { 'resource-files-json': '{' })
    await dialog.get('[data-field="submit-resource"]').trigger('submit')
    dialog = wrapper.get('[role="dialog"]')
    expect(dialog.get('[data-field="resource-form-error"]').text()).toBe('files_json不是合法 JSON')

    setFields(dialog, { 'resource-files-json': '{"RELEASE.md":"内容"}' })
    await dialog.get('[data-field="resource-builtin"]').setValue(true)
    await dialog.get('[data-field="submit-resource"]').trigger('submit')
    await vi.waitFor(() => expect(createResource).toHaveBeenCalledTimes(1))
    expect(createResource.mock.calls[0]?.[0]).toEqual({
      kind: 'skill',
      request: {
        name: '发布规范',
        description: '发布前检查清单',
        files_json: { 'RELEASE.md': '内容' },
        builtin: true,
      },
    })
  })

  it('validates config fields and creates a config resource', async () => {
    const wrapper = await mountLibrary()
    await wrapper.get('[data-field="new-resource"]').trigger('click')
    let dialog = wrapper.get('[role="dialog"]')
    await dialog.get('[data-field="resource-kind-config"]').trigger('click')
    dialog = wrapper.get('[role="dialog"]')
    setFields(dialog, { 'resource-name': 'agent 配置' })
    await dialog.get('[data-field="submit-resource"]').trigger('submit')
    dialog = wrapper.get('[role="dialog"]')
    expect(dialog.get('[data-field="resource-form-error"]').text()).toBe('请填写 agent_kind')

    setFields(dialog, { 'resource-agent-kind': 'dsh' })
    await dialog.get('[data-field="submit-resource"]').trigger('submit')
    dialog = wrapper.get('[role="dialog"]')
    expect(dialog.get('[data-field="resource-form-error"]').text()).toBe('请填写 format')

    setFields(dialog, { 'resource-format': 'json' })
    await dialog.get('[data-field="submit-resource"]').trigger('submit')
    dialog = wrapper.get('[role="dialog"]')
    expect(dialog.get('[data-field="resource-form-error"]').text()).toBe('请填写 body')

    setFields(dialog, { 'resource-body': '{"approval":true}' })
    await dialog.get('[data-field="submit-resource"]').trigger('submit')
    await vi.waitFor(() => expect(createResource).toHaveBeenCalledTimes(1))
    expect(createResource.mock.calls[0]?.[0]).toEqual({
      kind: 'config',
      request: { agent_kind: 'dsh', format: 'json', body: '{"approval":true}' },
    })
  })

  it('validates profile fields and creates a profile with all optional bindings', async () => {
    liveResources = [
      provider('prov-1', '主模型'), mcp('mcp-1'), skill('skill-1'), config('cfg-1'),
    ]
    const wrapper = await mountLibrary()
    await wrapper.get('[data-field="new-profile"]').trigger('click')
    let dialog = wrapper.get('[role="dialog"]')
    await dialog.get('[data-field="submit-profile"]').trigger('submit')
    dialog = wrapper.get('[role="dialog"]')
    expect(dialog.get('[data-field="profile-form-error"]').text()).toBe('请选择项目')

    await dialog.get('[data-field="profile-project"]').setValue('proj-1')
    dialog = wrapper.get('[role="dialog"]')
    setFields(dialog, { 'profile-name': '全绑定环境档' })
    await dialog.get('[data-field="submit-profile"]').trigger('submit')
    dialog = wrapper.get('[role="dialog"]')
    expect(dialog.get('[data-field="profile-form-error"]').text()).toBe('请填写 agent_id')

    setFields(dialog, { 'profile-agent-id': 'dsh', 'profile-pre-actions-json': '{' })
    await dialog.get('[data-field="submit-profile"]').trigger('submit')
    dialog = wrapper.get('[role="dialog"]')
    expect(dialog.get('[data-field="profile-form-error"]').text()).toBe('pre_actions_json 不是合法 JSON')

    setFields(dialog, { 'profile-pre-actions-json': '{}' })
    await dialog.get('[data-field="submit-profile"]').trigger('submit')
    dialog = wrapper.get('[role="dialog"]')
    expect(dialog.get('[data-field="profile-form-error"]').text()).toBe('pre_actions_json 必须是 JSON 数组')

    await dialog.get('[data-field="profile-provider-id"]').setValue('prov-1')
    await dialog.get('[data-field="profile-config-id"]').setValue('cfg-1')
    await dialog.get('[data-field="profile-mcp-ids"]').setValue(['mcp-1'])
    await dialog.get('[data-field="profile-skill-ids"]').setValue(['skill-1'])
    setFields(dialog, { 'profile-pre-actions-json': '[{"op":"setup"}]' })
    await dialog.get('[data-field="submit-profile"]').trigger('submit')

    await vi.waitFor(() => expect(createProfile).toHaveBeenCalledTimes(1))
    expect(createProfile.mock.calls[0]?.[1]).toEqual({
      name: '全绑定环境档',
      agent_id: 'dsh',
      provider_id: 'prov-1',
      config_id: 'cfg-1',
      mcp_ids: ['mcp-1'],
      skill_ids: ['skill-1'],
      pre_actions_json: '[{"op":"setup"}]',
    })
  })

  it('reports rejected profile mutations without closing the drawer', async () => {
    liveProfiles = [profile('prof-1', 'proj-1')]
    const wrapper = await mountLibrary()
    createProfile.mockRejectedValueOnce(new Error('项目没有配置 agent'))
    await wrapper.get('[data-field="new-profile"]').trigger('click')
    let dialog = wrapper.get('[role="dialog"]')
    await dialog.get('[data-field="profile-project"]').setValue('proj-1')
    setFields(dialog, { 'profile-name': '被拒绝的环境档', 'profile-agent-id': 'dsh' })
    await dialog.get('[data-field="submit-profile"]').trigger('submit')
    dialog = wrapper.get('[role="dialog"]')
    expect(dialog.get('[data-field="profile-form-error"]').text()).toBe('项目没有配置 agent')

    await dialog.get('[data-action="close-profile-drawer"]').trigger('click')
    updateProfile.mockRejectedValueOnce(new Error('更新冲突'))
    await wrapper.get('[data-action="edit-profile"][data-profile-id="prof-1"]').trigger('click')
    dialog = wrapper.get('[role="dialog"]')
    setFields(dialog, { 'profile-name': '改名失败' })
    await dialog.get('[data-field="submit-profile"]').trigger('submit')
    dialog = wrapper.get('[role="dialog"]')
    expect(dialog.get('[data-field="profile-form-error"]').text()).toBe('更新冲突')
  })

  it('shows delete failures and honours delete cancellation', async () => {
    liveResources = [provider('prov-1', '主模型')]
    liveProfiles = [profile('prof-1', 'proj-1')]
    const wrapper = await mountLibrary()

    await wrapper.get('[data-action="delete-resource"][data-resource-id="prov-1"]').trigger('click')
    await wrapper.get('[data-action="cancel-delete-resource"]').trigger('click')
    expect(deleteResource).not.toHaveBeenCalled()
    expect(wrapper.get('[data-action="delete-resource"][data-resource-id="prov-1"]').attributes('data-confirming')).toBeUndefined()

    deleteResource.mockRejectedValueOnce(new Error('资源被环境档引用'))
    await wrapper.get('[data-action="delete-resource"][data-resource-id="prov-1"]').trigger('click')
    await wrapper.get('[data-action="delete-resource"][data-resource-id="prov-1"]').trigger('click')
    await vi.waitFor(() =>
      expect(wrapper.get('[data-field="resource-action-error"]').text()).toBe('资源被环境档引用'),
    )

    await wrapper.get('[data-action="delete-profile"][data-profile-id="prof-1"]').trigger('click')
    await wrapper.get('[data-action="cancel-delete-profile"]').trigger('click')
    expect(deleteProfile).not.toHaveBeenCalled()

    deleteProfile.mockRejectedValueOnce(new Error('环境档已被会话引用'))
    await wrapper.get('[data-action="delete-profile"][data-profile-id="prof-1"]').trigger('click')
    await wrapper.get('[data-action="delete-profile"][data-profile-id="prof-1"]').trigger('click')
    await vi.waitFor(() =>
      expect(wrapper.get('[data-field="profile-action-error"]').text()).toBe('环境档已被会话引用'),
    )
  })

  it('closes both drawers through their close, backdrop and cancel affordances', async () => {
    const wrapper = await mountLibrary()

    await wrapper.get('[data-field="new-resource"]').trigger('click')
    await wrapper.get('[data-action="close-resource-drawer"]').trigger('click')
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false)

    await wrapper.get('[data-field="new-resource"]').trigger('click')
    await wrapper.get('.fd-resource-drawer-backdrop').trigger('click')
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false)

    await wrapper.get('[data-field="new-resource"]').trigger('click')
    await wrapper.get('[data-action="cancel-resource-drawer"]').trigger('click')
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false)

    const vm = wrapper.getComponent(SettingsPage).vm as unknown as {
      openResourceDrawer(kind: ResourceKind): void
    }
    vm.openResourceDrawer('config')
    await flushPromises()
    expect(wrapper.get('[data-field="resource-kind-config"]').attributes('aria-selected')).toBe('true')
    await wrapper.get('[data-action="close-resource-drawer"]').trigger('click')

    await wrapper.get('[data-field="new-profile"]').trigger('click')
    await wrapper.get('[data-action="close-profile-drawer"]').trigger('click')
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false)

    await wrapper.get('[data-field="new-profile"]').trigger('click')
    await wrapper.get('.fd-resource-drawer-backdrop').trigger('click')
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false)

    await wrapper.get('[data-field="new-profile"]').trigger('click')
    await wrapper.get('[data-action="cancel-profile-drawer"]').trigger('click')
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false)
  })

  it('retries resource and profile loads from visible retry buttons', async () => {
    fetchResources.mockRejectedValueOnce(new Error('资源离线'))
    fetchProjects.mockRejectedValueOnce(new Error('项目离线'))
    const wrapper = mountPage('library')
    await flushPromises()
    // FD-16: exactly one retry button per section, and only in error state.
    for (const testid of ['settings-resources-retry', 'settings-profiles-retry'] as const) {
      const buttons = wrapper.findAll(`[data-testid="${testid}"]`)
      expect(buttons).toHaveLength(1)
      const button = buttons[0]
      expect(button?.element.tagName).toBe('BUTTON')
      expect(button?.text()).toBe('重试')
      expect(button?.isVisible()).toBe(true)
    }

    fetchResources.mockResolvedValue([])
    // Clicking either error-state retry reloads the whole library section
    // (retryResources/retryProfiles both force loadSection('library', true)),
    // so the still-failing projects side keeps its error. The retry click
    // awaits the trigger but the retry itself is fire-and-forget, so the
    // fresh load may still be in flight when this assertion runs; make the
    // profiles side fail again deterministically for the next click.
    fetchProjects.mockRejectedValue(new Error('项目离线'))
    const resourcesBefore = fetchResources.mock.calls.length
    await wrapper.get('[data-testid="settings-resources-retry"]').trigger('click')
    await flushPromises()
    // One fetch per resource kind (provider/mcp/skill/config).
    expect(fetchResources.mock.calls.length).toBe(resourcesBefore + 4)
    // The resource error cleared, so its retry button must be gone;
    // profiles is still in error state (projects mock fails the forced
    // reload) and keeps its single button.
    expect(wrapper.find('[data-testid="settings-resources-retry"]').exists()).toBe(false)
    expect(wrapper.findAll('[data-testid="settings-profiles-retry"]')).toHaveLength(1)

    fetchProjects.mockResolvedValue([])
    const projectsBefore = fetchProjects.mock.calls.length
    await wrapper.get('[data-testid="settings-profiles-retry"]').trigger('click')
    await flushPromises()
    expect(fetchProjects.mock.calls.length).toBe(projectsBefore + 1)
    // Both sections loaded: no retry button remains in the normal state.
    expect(wrapper.find('[data-testid="settings-resources-retry"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="settings-profiles-retry"]').exists()).toBe(false)
  })

  it('does not reload a section that already loaded, even with an empty result', async () => {
    fetchProjects.mockResolvedValue([])
    const wrapper = mountPage('library')
    await flushPromises()
    expect(fetchResources).toHaveBeenCalledTimes(4)
    expect(fetchProjects).toHaveBeenCalledTimes(1)
    // Opening the profile drawer refetches projects once while the project
    // list is still empty (beginProfileDrawer loads when projects is empty);
    // the loaded flags keep resources/profiles themselves from reloading.
    await wrapper.get('[data-field="new-profile"]').trigger('click')
    await flushPromises()
    expect(fetchProjects).toHaveBeenCalledTimes(2)
    expect(fetchResources).toHaveBeenCalledTimes(4)
    await wrapper.get('[data-action="close-profile-drawer"]').trigger('click')
    await wrapper.get('[data-field="new-resource"]').trigger('click')
    await flushPromises()
    expect(fetchResources).toHaveBeenCalledTimes(4)
  })

  it('requests library data when a drawer opens before the section has loaded', async () => {
    fetchProjects.mockResolvedValue([])
    const wrapper = mountPage('library')
    await wrapper.get('[data-field="new-profile"]').trigger('click')
    expect(wrapper.find('[role="dialog"]').exists()).toBe(true)
    // Drawer opens while the mount-time load is still in flight: the
    // in-flight guard reuses it instead of issuing a duplicate request.
    expect(fetchProjects).toHaveBeenCalledTimes(1)

    await flushPromises()
    await wrapper.get('[data-action="close-profile-drawer"]').trigger('click')
    const vm = wrapper.getComponent(SettingsPage).vm as unknown as {
      editProfile(value: ProfileView): void
    }
    vm.editProfile(profile('prof-edit', 'proj-1'))
    await flushPromises()
    // The settled load left projects empty, so the next drawer opening
    // issues exactly one new request.
    expect(fetchProjects).toHaveBeenCalledTimes(2)
  })

  it('supersedes a stale library load when retry fires during flight', async () => {
    let releaseStaleResources: ((rows: ResourceView[]) => void) | null = null
    let rejectStaleProjects: ((err: unknown) => void) | null = null
    const staleResources = new Promise<ResourceView[]>((resolve) => {
      releaseStaleResources = resolve
    })
    const staleProjects = new Promise<ProjectView[]>((_resolve, reject) => {
      rejectStaleProjects = reject as (err: unknown) => void
    })
    fetchResources.mockImplementationOnce(() => staleResources)
    fetchProjects.mockImplementationOnce(() => staleProjects)
    const wrapper = mountPage('library')
    // First (stale) load is in flight for both loaders (one call per
    // resource kind, so four fetchResources calls in total).
    expect(fetchResources).toHaveBeenCalledTimes(4)
    expect(fetchProjects).toHaveBeenCalledTimes(1)
    // FD-16: retry buttons exist only in error state, and both retry
    // handlers force-load the whole library section. Reject the initial
    // projects fetch so the profiles error button appears while the
    // resources stale load stays pending; clicking that button force-loads
    // both sides, superseding the pending resources epoch. The fresh
    // profiles reload re-calls fetchProjects (mockResolvedValue below).
    fetchProjects.mockResolvedValue([])
    fetchResources.mockResolvedValue([provider('prov-fresh', '新鲜')])
    ;(rejectStaleProjects as ((err: unknown) => void) | null)?.(new Error('初始项目读取失败'))
    await flushPromises()
    expect(wrapper.findAll('[data-testid="settings-profiles-retry"]')).toHaveLength(1)
    await wrapper.get('[data-testid="settings-profiles-retry"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('新鲜')
    // Stale resource success settles after the fresh one and must not
    // overwrite it (epoch guard in loadResources).
    ;(releaseStaleResources as ((rows: ResourceView[]) => void) | null)?.([provider('prov-stale', '过期')])
    await flushPromises()
    expect(wrapper.text()).toContain('新鲜')
    expect(wrapper.text()).not.toContain('过期')
  })

  it('does not refetch while a library load is already in flight', async () => {
    // Mount fires the watcher's immediate loadSection('library'); a second
    // loadProfiles() call without force (beginProfileDrawer when projects is
    // still empty) while that request is pending must hit the in-flight
    // guard instead of issuing a duplicate fetchProjects.
    let releaseProjects!: (value: ProjectView[]) => void
    fetchProjects.mockImplementation(() => new Promise<ProjectView[]>((resolve) => {
      releaseProjects = resolve
    }))
    const wrapper = mountPage('library')
    expect(fetchProjects).toHaveBeenCalledTimes(1)
    await wrapper.get('[data-field="new-profile"]').trigger('click')
    expect(fetchProjects).toHaveBeenCalledTimes(1)
    releaseProjects([])
    await flushPromises()
    expect(fetchProjects).toHaveBeenCalledTimes(1)
    // Fresh mount with projects present lets loadProfiles run to completion
    // (both epoch checks pass), then switching sections away and back must
    // not refetch either already-loaded section (loadSection guards).
    wrapper.unmount()
    fetchProjects.mockResolvedValue([project('proj-1', 'Alpha')])
    fetchProfiles.mockResolvedValue([])
    fetchResources.mockResolvedValue([])
    const again = mountPage('library')
    await flushPromises()
    expect(fetchProjects).toHaveBeenCalledTimes(2)
    await again.setProps({ section: 'device' })
    await again.setProps({ section: 'library' })
    await flushPromises()
    expect(fetchProjects).toHaveBeenCalledTimes(2)
  })

  it('supersedes a stale library load that rejects after a fresh retry', async () => {
    let rejectStaleResources: ((err: unknown) => void) | null = null
    let rejectStaleProjects: ((err: unknown) => void) | null = null
    const staleResources = new Promise<ResourceView[]>((_resolve, reject) => {
      rejectStaleResources = reject as (err: unknown) => void
    })
    const staleProjects = new Promise<ProjectView[]>((_resolve, reject) => {
      rejectStaleProjects = reject as (err: unknown) => void
    })
    fetchResources.mockImplementationOnce(() => staleResources)
    fetchResources.mockRejectedValue(new Error('fresh resources probe failed'))
    fetchProjects.mockImplementationOnce(() => staleProjects)
    fetchProjects.mockRejectedValue(new Error('fresh profiles probe failed'))
    const wrapper = mountPage('library')
    // FD-16: no retry buttons exist while the stale loads are in flight
    // (no error yet); settle them as failures to surface both buttons.
    ;(rejectStaleResources as ((err: unknown) => void) | null)?.(new Error('initial resources failed'))
    ;(rejectStaleProjects as ((err: unknown) => void) | null)?.(new Error('initial projects failed'))
    await flushPromises()
    await wrapper.get('[data-testid="settings-resources-retry"]').trigger('click')
    await wrapper.get('[data-testid="settings-profiles-retry"]').trigger('click')
    await flushPromises()
    const rejectRes = rejectStaleResources as ((err: unknown) => void) | null
    const rejectProj = rejectStaleProjects as ((err: unknown) => void) | null
    rejectRes?.(new Error('stale resources failed'))
    rejectProj?.(new Error('stale profiles failed'))
    await flushPromises()
    expect(wrapper.text()).toContain('fresh resources probe failed')
    expect(wrapper.text()).toContain('fresh profiles probe failed')
    expect(wrapper.text()).not.toContain('stale resources failed')
    expect(wrapper.text()).not.toContain('stale profiles failed')
  })
  it('does not issue a duplicate resource load while one is in flight after a create', async () => {
    liveResources = []
    liveProfiles = []
    // FD-16: the retry button now exists only in error state, so mount with
    // a failing load first to surface it, then retry into a pending load.
    fetchResources.mockRejectedValue(new Error('资源离线'))
    const wrapper = mountPage('library')
    await flushPromises()
    expect(wrapper.findAll('[data-testid="settings-resources-retry"]')).toHaveLength(1)
    // Start a second resource load and keep it pending, then submit a new
    // resource through the drawer: submitResource awaits loadResources()
    // without force, so the in-flight guard must absorb it (no extra
    // fetchResources calls beyond the pending load's four kind calls).
    const releaseKinds: Array<(rows: ResourceView[]) => void> = []
    fetchResources.mockImplementation(() => new Promise<ResourceView[]>((resolve) => {
      releaseKinds.push(resolve)
    }))
    const before = fetchResources.mock.calls.length
    await wrapper.get('[data-testid="settings-resources-retry"]').trigger('click')
    expect(fetchResources.mock.calls.length).toBe(before + 4)
    // Open the create drawer and submit; createResource resolves immediately
    // (live mock), then loadResources() must hit the guard.
    await wrapper.get('[data-field="new-resource"]').trigger('click')
    const dialog = wrapper.get('[role="dialog"]')
    setFields(dialog, {
      'resource-name': '新供应商',
      'resource-provider-kind': 'openai',
      'resource-base-url': 'https://api.example.com',
    })
    await dialog.get('[data-field="submit-resource"]').trigger('submit')
    await flushPromises()
    // createResource resolved (live mock) and submitResource awaited
    // loadResources() with no force; resourcesLoading was still true from
    // the pending retry load, so the guard absorbed the duplicate call.
    expect(fetchResources.mock.calls.length).toBe(before + 4)
    expect(createResource).toHaveBeenCalledTimes(1)
    for (const release of releaseKinds) release([])
    await flushPromises()
    expect(fetchResources.mock.calls.length).toBe(before + 4)
  })

  it('supersedes a stale profile load after its project fetch settles', async () => {
    // Cover the second epoch check in loadProfiles: a forced retry starts a
    // newer epoch while fetchProfiles from an older load is still pending;
    // when the stale rows settle they must be discarded.
    //
    // FD-16 chain: the profiles retry button exists only in error state, so
    // the first load is failed at fetchProfiles to surface it. Clicking it
    // force-loads; that load's fetchProjects resolves and its fetchProfiles
    // pends (staleProfiles2). A second forced retry cannot be clicked while
    // loading (no button), so the superseding epoch comes from the OTHER
    // side's error: resources fails during the same forced reload, and its
    // button then force-loads again — the last epoch wins.
    liveResources = []
    liveProfiles = [profile('prof-fresh', 'proj-1')]
    let rejectStaleProfiles!: (err: unknown) => void
    const staleProfiles = new Promise<ProfileView[]>((_resolve, reject) => {
      rejectStaleProfiles = reject as (err: unknown) => void
    })
    let releaseStaleProfiles2!: (value: ProfileView[]) => void
    const staleProfiles2 = new Promise<ProfileView[]>((resolve) => {
      releaseStaleProfiles2 = resolve
    })
    fetchProjects.mockResolvedValue([project('proj-1', 'Alpha')])
    fetchProfiles.mockImplementationOnce(() => staleProfiles)
    fetchProfiles.mockImplementationOnce(() => staleProfiles2)
    fetchProfiles.mockResolvedValue([profile('prof-fresh', 'proj-1')])
    const wrapper = mountPage('library')
    await flushPromises()
    expect(fetchProfiles).toHaveBeenCalledTimes(1)
    // Fail the initial profiles load so the error-state retry appears.
    rejectStaleProfiles(new Error('初始环境档读取失败'))
    await flushPromises()
    expect(wrapper.findAll('[data-testid="settings-profiles-retry"]')).toHaveLength(1)
    // Click profiles retry: force reload pends on staleProfiles2 (epoch N).
    // Resources also reloads in that click; make it fail so its retry button
    // appears and can start epoch N+1, superseding staleProfiles2.
    fetchResources.mockRejectedValue(new Error('资源离线'))
    await wrapper.get('[data-testid="settings-profiles-retry"]').trigger('click')
    await flushPromises()
    expect(wrapper.findAll('[data-testid="settings-resources-retry"]')).toHaveLength(1)
    // Click resources retry: force load again; profiles resolves fresh rows
    // now (fetchProfiles falls through to mockResolvedValue).
    await wrapper.get('[data-testid="settings-resources-retry"]').trigger('click')
    await flushPromises()
    // The fresh profiles load painted the Alpha row with its default profile.
    expect(wrapper.text()).toContain('Alpha')
    expect(wrapper.text()).toContain('默认')
    // Settle the superseded fetchProfiles last: its rows must be dropped.
    releaseStaleProfiles2([profile('prof-stale', 'proj-1')])
    await flushPromises()
    expect(wrapper.text()).toContain('默认')
    expect(wrapper.findAll('[data-profile-id="prof-stale"]')).toHaveLength(0)
  })
})

describe('SettingsPage resource edit / credential refill', () => {
  it('opens the drawer prefilled, submits empty secret via updateResource', async () => {
    fetchResources.mockResolvedValue([provider('prov-1', 'OpenAI')])
    const wrapper = mountPage('library')
    await flushPromises()
    await wrapper.get('[data-action="edit-resource"][data-resource-id="prov-1"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('#fd-resource-drawer-title').text()).toContain('编辑资源')
    expect(wrapper.get('#fd-resource-drawer-title').text()).toContain('留空 secret = 不改凭证')
    expect((wrapper.get('[data-field="resource-name"]').element as HTMLInputElement).value).toBe('OpenAI')
    expect((wrapper.get('[data-field="resource-base-url"]').element as HTMLInputElement).value).toBe('https://api.example.com')
    await wrapper.get('[data-field="submit-resource"]').trigger('submit')
    await flushPromises()
    expect(createResource).not.toHaveBeenCalled()
    expect(updateResource).toHaveBeenCalledTimes(1)
    const [kind, id, body] = updateResource.mock.calls[0] ?? []
    expect(kind).toBe('provider')
    expect(id).toBe('prov-1')
    expect((body as Record<string, unknown>)?.secret).toBeUndefined()
  })

  it('prefills mcp, skill and config edit forms from their views', async () => {
    fetchResources.mockResolvedValue([mcp('mcp-1'), skill('skill-1'), config('cfg-1')])
    const wrapper = mountPage('library')
    await flushPromises()

    await wrapper.get('[data-action="edit-resource"][data-resource-id="mcp-1"]').trigger('click')
    await flushPromises()
    expect((wrapper.get('[data-field="resource-command"]').element as HTMLInputElement).value).toBe('mcp-fs')
    expect((wrapper.get('[data-field="resource-url"]').element as HTMLInputElement).value).toBe('')
    expect((wrapper.get('[data-field="resource-args-json"]').element as HTMLInputElement).value).toBe('')
    expect(wrapper.get('label[for="fd-resource-secret"]').text()).toBe('新 secret（可选，留空不改）')
    await wrapper.get('[data-action="cancel-resource-drawer"]').trigger('click')
    await flushPromises()

    await wrapper.get('[data-action="edit-resource"][data-resource-id="skill-1"]').trigger('click')
    await flushPromises()
    expect((wrapper.get('[data-field="resource-description"]').element as HTMLTextAreaElement).value).toBe('改写文档')
    expect((wrapper.get('[data-field="resource-files-json"]').element as HTMLTextAreaElement).value).toBe('["SKILL.md"]')
    expect((wrapper.get('[data-field="resource-builtin"]').element as HTMLInputElement).checked).toBe(true)
    await wrapper.get('[data-action="cancel-resource-drawer"]').trigger('click')
    await flushPromises()

    await wrapper.get('[data-action="edit-resource"][data-resource-id="cfg-1"]').trigger('click')
    await flushPromises()
    expect((wrapper.get('[data-field="resource-agent-kind"]').element as HTMLInputElement).value).toBe('dsh')
    expect((wrapper.get('[data-field="resource-format"]').element as HTMLInputElement).value).toBe('json')
    expect((wrapper.get('[data-field="resource-body"]').element as HTMLTextAreaElement).value).toBe('{}')
  })

  it('prefills null model/command and empty skill files as empty fields', async () => {
    // Hub may hand back null for an unset default model / command, and an
    // empty files_json for a skill without a captured file list; the form
    // must show blank inputs rather than crashing on the nulls.
    const bareProvider: ResourceView = {
      kind: 'provider',
      view: { provider_id: 'prov-bare', name: '裸', kind: 'openai', base_url: '', default_model: null, credential: null },
    }
    const bareMcp: ResourceView = {
      kind: 'mcp',
      view: { mcp_id: 'mcp-bare', name: '裸', transport: 'http', command: null, args_json: null, url: null, env_json: null, credential: null },
    }
    const bareSkill: ResourceView = {
      kind: 'skill',
      view: { skill_id: 'skill-bare', name: '裸', description: '', files_json: '', builtin: false, credential: null },
    }
    fetchResources.mockResolvedValue([bareProvider, bareMcp, bareSkill])
    const wrapper = mountPage('library')
    await flushPromises()

    await wrapper.get('[data-action="edit-resource"][data-resource-id="prov-bare"]').trigger('click')
    await flushPromises()
    expect((wrapper.get('[data-field="resource-default-model"]').element as HTMLInputElement).value).toBe('')
    await wrapper.get('[data-action="cancel-resource-drawer"]').trigger('click')
    await flushPromises()

    await wrapper.get('[data-action="edit-resource"][data-resource-id="mcp-bare"]').trigger('click')
    await flushPromises()
    expect((wrapper.get('[data-field="resource-command"]').element as HTMLInputElement).value).toBe('')
    await wrapper.get('[data-action="cancel-resource-drawer"]').trigger('click')
    await flushPromises()

    await wrapper.get('[data-action="edit-resource"][data-resource-id="skill-bare"]').trigger('click')
    await flushPromises()
    expect((wrapper.get('[data-field="resource-files-json"]').element as HTMLTextAreaElement).value).toBe('')
    expect((wrapper.get('[data-field="resource-builtin"]').element as HTMLInputElement).checked).toBe(false)
  })

  it('shows the update failure wording when an edit submit rejects', async () => {
    fetchResources.mockResolvedValue([provider('prov-1', 'OpenAI')])
    updateResource.mockRejectedValueOnce(new Error('服务端拒绝更新'))
    const wrapper = mountPage('library')
    await flushPromises()
    await wrapper.get('[data-action="edit-resource"][data-resource-id="prov-1"]').trigger('click')
    await flushPromises()
    await wrapper.get('[data-field="submit-resource"]').trigger('submit')
    await flushPromises()
    expect(wrapper.get('[data-field="resource-form-error"]').text()).toBe('服务端拒绝更新')
  })

  it('sends a filled new secret on refill', async () => {
    fetchResources.mockResolvedValue([provider('prov-1', 'OpenAI')])
    const wrapper = mountPage('library')
    await flushPromises()
    await wrapper.get('[data-action="edit-resource"][data-resource-id="prov-1"]').trigger('click')
    await flushPromises()
    await wrapper.get('[data-field="resource-secret"]').setValue('sk-refill')
    await wrapper.get('[data-field="submit-resource"]').trigger('submit')
    await flushPromises()
    const [, , body] = updateResource.mock.calls[0] ?? []
    expect((body as Record<string, unknown>)?.secret).toBe('sk-refill')
  })

  it('discards a stale profile rejection after a fresh retry painted rows', async () => {
    // Cover the error-path epoch check in loadProfiles: a load still pending
    // at fetchProfiles when a forced retry supersedes it; its late rejection
    // must not clear the fresh rows or raise the error banner. Chain mirrors
    // the stale-success test: fail the initial profiles load to surface its
    // retry; click it (epoch N) with resources failing so resources retry
    // appears; click resources retry (epoch N+1) whose profiles resolve
    // fresh; only then reject the epoch-N fetchProfiles.
    fetchProjects.mockResolvedValue([project('proj-1', 'Alpha')])
    let rejectStaleProfiles2!: (err: unknown) => void
    const staleProfiles2 = new Promise<ProfileView[]>((_resolve, reject) => {
      rejectStaleProfiles2 = reject as (err: unknown) => void
    })
    let rejectInitial!: (err: unknown) => void
    const initialProfiles = new Promise<ProfileView[]>((_resolve, reject) => {
      rejectInitial = reject as (err: unknown) => void
    })
    fetchProfiles.mockImplementationOnce(() => initialProfiles)
    fetchProfiles.mockImplementationOnce(() => staleProfiles2)
    fetchProfiles.mockResolvedValue([profile('prof-fresh', 'proj-1')])
    const wrapper = mountPage('library')
    await flushPromises()
    rejectInitial(new Error('初始环境档读取失败'))
    await flushPromises()
    expect(wrapper.findAll('[data-testid="settings-profiles-retry"]')).toHaveLength(1)
    fetchResources.mockRejectedValue(new Error('资源离线'))
    await wrapper.get('[data-testid="settings-profiles-retry"]').trigger('click')
    await flushPromises()
    expect(wrapper.findAll('[data-testid="settings-resources-retry"]')).toHaveLength(1)
    await wrapper.get('[data-testid="settings-resources-retry"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('Alpha')
    expect(wrapper.text()).toContain('默认')
    rejectStaleProfiles2(new Error('stale profiles failed'))
    await flushPromises()
    expect(wrapper.text()).toContain('Alpha')
    expect(wrapper.text()).toContain('默认')
    expect(wrapper.text()).not.toContain('stale profiles failed')
    expect(wrapper.findAll('[data-testid="settings-profiles-retry"]')).toHaveLength(0)
  })

  it('discards a stale profile success after a fresh retry painted rows', async () => {
    // Cover the success-path epoch check after the project fetch settles:
    // a profile load still pending at fetchProfiles when a forced retry
    // supersedes it must not overwrite the fresh rows. Chain mirrors the
    // stale-success test below it: fail the initial profiles load to
    // surface its retry; click it (epoch N) with resources failing so the
    // resources retry appears; click the resources retry (epoch N+1)
    // whose profiles resolve fresh; only then resolve the epoch-N
    // fetchProfiles with stale rows.
    fetchProjects.mockResolvedValue([project('proj-1', 'Alpha')])
    let resolveStaleProfiles!: (rows: ProfileView[]) => void
    const staleProfiles = new Promise<ProfileView[]>((resolve) => {
      resolveStaleProfiles = resolve
    })
    let rejectInitial!: (err: unknown) => void
    const initialProfiles = new Promise<ProfileView[]>((_resolve, reject) => {
      rejectInitial = reject as (err: unknown) => void
    })
    fetchProfiles.mockImplementationOnce(() => initialProfiles)
    fetchProfiles.mockImplementationOnce(() => staleProfiles)
    fetchProfiles.mockResolvedValue([profile('prof-fresh', 'proj-1')])
    const wrapper = mountPage('library')
    await flushPromises()
    rejectInitial(new Error('初始环境档读取失败'))
    await flushPromises()
    expect(wrapper.findAll('[data-testid="settings-profiles-retry"]')).toHaveLength(1)
    fetchResources.mockRejectedValue(new Error('资源离线'))
    await wrapper.get('[data-testid="settings-profiles-retry"]').trigger('click')
    await flushPromises()
    expect(wrapper.findAll('[data-testid="settings-resources-retry"]')).toHaveLength(1)
    fetchResources.mockResolvedValue([provider('prov-fresh', '新鲜')])
    await wrapper.get('[data-testid="settings-resources-retry"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('Alpha')
    expect(wrapper.text()).toContain('默认')
    resolveStaleProfiles([profile('prof-stale', 'proj-1')])
    await flushPromises()
    expect(wrapper.text()).toContain('Alpha')
    expect(wrapper.text()).toContain('默认')
    expect(wrapper.findAll('[data-testid="settings-profiles-retry"]')).toHaveLength(0)
  })

  it('discards a stale resource success after a fresh retry painted rows', async () => {
    // Cover the success-path epoch check in loadResources: a resource
    // load still pending at fetchResources when a forced retry supersedes
    // it must not overwrite the fresh rows. loadResources fans out one
    // fetchResources call per RESOURCE_KIND (4), so pend each epoch with
    // four calls returning the same deferred promise. Chain mirrors the
    // stale profiles test: fail the initial resources load to surface
    // its retry; click it (epoch N) with profiles failing so the profiles
    // retry appears; click the profiles retry (epoch N+1) whose
    // resources resolve fresh; only then resolve the epoch-N resources
    // fetch with stale rows.
    let rejectInitial!: (err: unknown) => void
    const initialResources = new Promise<ResourceView[]>((_resolve, reject) => {
      rejectInitial = reject as (err: unknown) => void
    })
    let resolveStaleResources!: (rows: ResourceView[]) => void
    const staleResources = new Promise<ResourceView[]>((resolve) => {
      resolveStaleResources = resolve
    })
    for (let kind = 0; kind < 4; kind += 1) {
      fetchResources.mockImplementationOnce(() => initialResources)
    }
    for (let kind = 0; kind < 4; kind += 1) {
      fetchResources.mockImplementationOnce(() => staleResources)
    }
    fetchResources.mockResolvedValue([provider('prov-fresh', '新鲜')])
    fetchProjects.mockResolvedValue([])
    fetchProfiles.mockResolvedValue([])
    const wrapper = mountPage('library')
    await flushPromises()
    rejectInitial(new Error('初始资源读取失败'))
    await flushPromises()
    expect(wrapper.findAll('[data-testid="settings-resources-retry"]')).toHaveLength(1)
    fetchProfiles.mockRejectedValue(new Error('环境档离线'))
    fetchProjects.mockRejectedValue(new Error('项目离线'))
    await wrapper.get('[data-testid="settings-resources-retry"]').trigger('click')
    await flushPromises()
    expect(wrapper.findAll('[data-testid="settings-profiles-retry"]')).toHaveLength(1)
    await wrapper.get('[data-testid="settings-profiles-retry"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('新鲜')
    resolveStaleResources([provider('prov-stale', '过期')])
    await flushPromises()
    expect(wrapper.text()).toContain('新鲜')
    expect(wrapper.text()).not.toContain('过期')
    expect(wrapper.findAll('[data-testid="settings-resources-retry"]')).toHaveLength(0)
  })

  it('discards a stale resource rejection after a fresh retry failed', async () => {
    // Cover the catch-path epoch check in loadResources (the `return`
    // after `epoch !== resourcesEpoch` in catch): the forced retry paints
    // its own error first, then the superseded load rejects late and must
    // leave that error untouched. Invoke the loaders directly through vm
    // because no retry button exists while the first load is in flight.
    let rejectStaleResources!: (err: unknown) => void
    const staleResources = new Promise<ResourceView[]>((_resolve, reject) => {
      rejectStaleResources = reject as (err: unknown) => void
    })
    fetchResources.mockImplementation(() => staleResources)
    fetchProjects.mockResolvedValue([])
    fetchProfiles.mockResolvedValue([])
    const wrapper = mountPage('library')
    await flushPromises()
    const vm = wrapper.getComponent(SettingsPage).vm as unknown as {
      loadResources(force?: boolean): Promise<void>
    }
    fetchResources.mockRejectedValue(new Error('fresh resources failed'))
    await vm.loadResources(true)
    await flushPromises()
    expect(wrapper.text()).toContain('fresh resources failed')
    rejectStaleResources(new Error('stale resources failed'))
    await flushPromises()
    expect(wrapper.text()).toContain('fresh resources failed')
    expect(wrapper.text()).not.toContain('stale resources failed')
  })

  it('discards a stale profile load superseded while fetching projects', async () => {
    // Cover the first epoch check in loadProfiles (right after
    // fetchProjects settles): the forced retry completes and paints its
    // rows first, then the superseded load's project fetch resolves and
    // must return without touching projects/profiles.
    let resolveStaleProjects!: (rows: ProjectView[]) => void
    const staleProjects = new Promise<ProjectView[]>((resolve) => {
      resolveStaleProjects = resolve
    })
    fetchProjects.mockImplementationOnce(() => staleProjects)
    fetchResources.mockResolvedValue([])
    const wrapper = mountPage('library')
    await flushPromises()
    const vm = wrapper.getComponent(SettingsPage).vm as unknown as {
      loadProfiles(force?: boolean): Promise<void>
    }
    fetchProjects.mockResolvedValue([project('proj-1', 'Alpha')])
    fetchProfiles.mockResolvedValue([profile('prof-fresh', 'proj-1')])
    await vm.loadProfiles(true)
    await flushPromises()
    expect(wrapper.text()).toContain('Alpha')
    expect(wrapper.text()).toContain('默认')
    resolveStaleProjects([])
    await flushPromises()
    expect(wrapper.text()).toContain('Alpha')
    expect(wrapper.text()).toContain('默认')
    expect(wrapper.findAll('[data-testid="settings-profiles-retry"]')).toHaveLength(0)
  })
})
