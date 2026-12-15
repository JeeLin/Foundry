import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { beforeEach, expect, vi } from 'vitest'
import App from './App.vue'
import HomePage from './components/HomePage.vue'
import SettingsPage from './components/SettingsPage.vue'
import type { AgentView, SessionState } from './api'
import { REPO_NOT_CREATED_MESSAGE, TASK_NO_BRANCH_MESSAGE } from './api'
import { AGENT_STATE_READY } from './agent-state'

export const probe = (kind: SessionState['kind'], externalAccess = false): SessionState => ({
  kind,
  external_access: externalAccess,
})

export const readyAgent: AgentView = {
  scan_id: 'scan-1',
  node_id: 'mac-mini',
  agent_id: 'dsh',
  state: AGENT_STATE_READY,
  capabilities: [],
  note: null,
  detected_bin: '/usr/local/bin/dsh',
  is_custom: false,
  scanned_at: '2026-12-03T00:00:00Z',
}

// Keep the real hint constants so an assertion against them pins the real
// `api.ts` text; only the network functions are replaced with spies.
vi.mock('./api', async () => {
  const actual = (await vi.importActual('./api')) as Record<string, unknown>
  return {
    ...actual,
    login: vi.fn(),
    setup: vi.fn(),
    logout: vi.fn(),
    changePassword: vi.fn(),
    fetchDevices: vi.fn(),
    fetchHome: vi.fn(),
    promoteSession: vi.fn(),
    demoteSession: vi.fn(),
    fetchAgents: vi.fn(),
    fetchTokens: vi.fn(),
    fetchProjectRepo: vi.fn(),
    createProjectRepo: vi.fn(),
    fetchCredentials: vi.fn(),
    createCredential: vi.fn(),
    deleteCredential: vi.fn(),
    requeueOutbox: vi.fn(),
    fetchRemotes: vi.fn(),
    createRemote: vi.fn(),
    fetchOutbox: vi.fn(),
    fetchTaskDiff: vi.fn(),
    pushRemote: vi.fn(),
    fetchProjects: vi.fn(),
    fetchProfiles: vi.fn(),
    fetchBindings: vi.fn(),
    createProject: vi.fn(),
    archiveProject: vi.fn(),
    restoreProject: vi.fn(),
    fetchTasks: vi.fn(),
    createTask: vi.fn(),
    assignTask: vi.fn(),
    retryTask: vi.fn(),
    updateTaskAllowLists: vi.fn(),
    fetchExecutions: vi.fn(),
    fetchSessions: vi.fn(),
    fetchSessionEvents: vi.fn(),
    fetchAgentSessions: vi.fn(),
    createSession: vi.fn(),
    importSession: vi.fn(),
    sendPrompt: vi.fn(),
    cancelSession: vi.fn(),
    createToken: vi.fn(),
    revokeToken: vi.fn(),
    rescanAgents: vi.fn(),
    renameDevice: vi.fn(),
    probeInitialized: vi.fn(),
  }
})

const api = await import('./api')
export const mockedLogin = vi.mocked(api.login)
export const mockedSetup = vi.mocked(api.setup)
export const mockedLogout = vi.mocked(api.logout)
export const mockedChangePassword = vi.mocked(api.changePassword)
export const mockedFetch = vi.mocked(api.fetchDevices)
export const mockedFetchHome = vi.mocked(api.fetchHome)
export const mockedPromoteSession = vi.mocked(api.promoteSession)
export const mockedDemoteSession = vi.mocked(api.demoteSession)
export const mockedFetchAgents = vi.mocked(api.fetchAgents)
export const mockedFetchTokens = vi.mocked(api.fetchTokens)
export const mockedFetchProjects = vi.mocked(api.fetchProjects)
export const mockedFetchProfiles = vi.mocked(api.fetchProfiles)
export const mockedFetchBindings = vi.mocked(api.fetchBindings)
export const mockedCreateProject = vi.mocked(api.createProject)
export const mockedArchiveProject = vi.mocked(api.archiveProject)
export const mockedRestoreProject = vi.mocked(api.restoreProject)
export const mockedFetchTasks = vi.mocked(api.fetchTasks)
export const mockedCreateTask = vi.mocked(api.createTask)
export const mockedAssignTask = vi.mocked(api.assignTask)
export const mockedRetryTask = vi.mocked(api.retryTask)
export const mockedUpdateTaskAllowLists = vi.mocked(api.updateTaskAllowLists)
export const mockedFetchExecutions = vi.mocked(api.fetchExecutions)
export const mockedFetchSessions = vi.mocked(api.fetchSessions)
export const mockedFetchSessionEvents = vi.mocked(api.fetchSessionEvents)
export const mockedFetchAgentSessions = vi.mocked(api.fetchAgentSessions)
export const mockedCreateSession = vi.mocked(api.createSession)
export const mockedImportSession = vi.mocked(api.importSession)
export const mockedSendPrompt = vi.mocked(api.sendPrompt)
export const mockedCancelSession = vi.mocked(api.cancelSession)
export const mockedCreateToken = vi.mocked(api.createToken)
export const mockedRevokeToken = vi.mocked(api.revokeToken)
export const mockedRescanAgents = vi.mocked(api.rescanAgents)
export const mockedRenameDevice = vi.mocked(api.renameDevice)
export const mockedProbe = vi.mocked(api.probeInitialized)
export const mockedFetchProjectRepo = vi.mocked(api.fetchProjectRepo)
export const mockedCreateProjectRepo = vi.mocked(api.createProjectRepo)
export const mockedFetchCredentials = vi.mocked(api.fetchCredentials)
export const mockedCreateCredential = vi.mocked(api.createCredential)
export const mockedDeleteCredential = vi.mocked(api.deleteCredential)
export const mockedRequeueOutbox = vi.mocked(api.requeueOutbox)
export const mockedFetchRemotes = vi.mocked(api.fetchRemotes)
export const mockedCreateRemote = vi.mocked(api.createRemote)
export const mockedFetchOutbox = vi.mocked(api.fetchOutbox)
export const mockedFetchTaskDiff = vi.mocked(api.fetchTaskDiff)
export const mockedPushRemote = vi.mocked(api.pushRemote)

export interface AuthField {
  selector: string
  value: string
}

export interface SubmitOptions {
  mode?: 'login' | 'setup'
  fields: AuthField[]
  /** Expected alert text; when omitted the flow must reach the project page. */
  expectedAlert?: string
}

/** One parameterized helper for both login and first-run setup submissions. */
export async function submitAuthCredentials(options: SubmitOptions): Promise<VueWrapper> {
  // Counted from this mount, so a helper call inside a test that already
  // mounted once is not confused by the previous mount's probe call.
  // Each login starts from an unhashed origin; tests that need a hashed page
  // set it explicitly before mounting via their own mount() call.
  window.location.hash = ''
  const probesBefore = mockedProbe.mock.calls.length
  const wrapper = mount(App)
  // The probe resolves during onMounted; wait until it has settled and let the
  // DOM apply the resulting single-card mode before typing. The mode comes from
  // the probe state (set by each caller through the mocked probe), not a tab.
  await vi.waitFor(() => expect(mockedProbe.mock.calls.length).toBeGreaterThan(probesBefore))
  await flushPromises()
  const wanted = options.mode === 'setup' ? 'setup' : 'login'
  const wantedForm = wanted === 'setup' ? '#fd-setup-form' : '#fd-login-form'
  const otherForm = wanted === 'setup' ? '#fd-login-form' : '#fd-setup-form'
  await vi.waitFor(() => expect(wrapper.find(wantedForm).exists()).toBe(true))
  expect(wrapper.find(otherForm).exists()).toBe(false)
  // Setup only exists on a fresh hub, so a setup submission implies a probe
  // that reported "never initialized".
  for (const field of options.fields) {
    const input = wrapper.get(field.selector)
    ;(input.element as HTMLInputElement).value = field.value
    await input.trigger('input')
  }
  await wrapper.get('form').trigger('submit')
  if (options.expectedAlert !== undefined) {
    await vi.waitFor(() => expect(wrapper.get('[data-testid="login-error"]').text()).toBe(options.expectedAlert))
  } else {
    await vi.waitFor(() => expect(wrapper.findComponent(HomePage).exists()).toBe(true))
  }
  // The project page paints before the session list lands; assertions on
  // conversation sessions need the trailing read to settle.
  await flushPromises()
  return wrapper
}

export type SettingsSection = 'device' | 'agent' | 'library'
export type SettingsView = 'panel' | 'join'

export interface AppVm {
  activePage: string
  conversationOpen: boolean
  settingsSection: SettingsSection
  settingsView: SettingsView
  openProjectTasks(projectId: string): Promise<void>
  openNewConversation(): Promise<void>
  navigate(page: string): Promise<void>
  openTaskDetail(taskId: string): Promise<void>
  refreshWorkspace(): Promise<void>
}

export const appVm = (wrapper: VueWrapper) => wrapper.vm as unknown as AppVm

/** Put an already authenticated wrapper into a settings view for data tests. */
export async function showSettings(
  wrapper: VueWrapper,
  section: SettingsSection = 'device',
  view: SettingsView = 'panel',
): Promise<void> {
  const vm = appVm(wrapper)
  vm.activePage = 'settings'
  vm.settingsSection = section
  vm.settingsView = view
  window.location.hash = '#/settings'
  // Wait for the actual render target, not just for the state mutation to be
  // assigned: a leaked project hash must fail here instead of later.
  await vi.waitFor(() => expect(wrapper.findComponent(SettingsPage).exists()).toBe(true))
  await flushPromises()
}

/**
 * A device agent detail opened earlier stays selected in the App state and
 * would mask the device/agent panel; clearing it reproduces "back to overview".
 */
export function resetSelectedAgent(wrapper: VueWrapper): void {
  const vm = wrapper.vm as unknown as { selectedAgent: AgentView | null }
  vm.selectedAgent = null
}

/** Open the internal task board without depending on the removed top-level nav. */
export async function showProjectTasks(wrapper: VueWrapper, projectId = 'proj-1'): Promise<void> {
  await appVm(wrapper).openProjectTasks(projectId)
  await flushPromises()
}

/** Open a fresh conversation through the independent conversation action. */
export async function showNewSession(wrapper: VueWrapper): Promise<void> {
  await appVm(wrapper).openNewConversation()
  await flushPromises()
}

/** The session list now lives inside the conversation page, not the shell. */
export async function showSessionList(wrapper: VueWrapper): Promise<void> {
  await showNewSession(wrapper)
}

/** Password-only submission through the shared parameterized helper. */
export const login = (password = 'secret', expectedAlert?: string) =>
  submitAuthCredentials({
    fields: [{ selector: '#fd-password', value: password }],
    expectedAlert,
  })

export const setup = (expectedAlert?: string) =>
  submitAuthCredentials({
    mode: 'setup',
    fields: [
      { selector: '#fd-setup-token', value: 'printed-token' },
      { selector: '#fd-setup-password', value: 'initial-secret' },
    ],
    expectedAlert,
  })

/** Mount inside a controlled page origin so both hubUrl branches are exercised. */
export async function withPageOrigin(
  protocol: string,
  host: string,
  assertion: (wrapper: VueWrapper) => Promise<void>,
): Promise<void> {
  const original = Object.getOwnPropertyDescriptor(window, 'location')
  // The stubbed location has no real hash setter; pin the empty hash so the
  // post-login `syncPageFromHash()` resolves to the project page, as the
  // default `login()` helper expects.
  Object.defineProperty(window, 'location', {
    configurable: true,
    value: { protocol, host, hash: '' },
  })
  try {
    const wrapper = await login()
    await flushPromises()
    await assertion(wrapper)
  } finally {
    if (original) {
      Object.defineProperty(window, 'location', original)
    } else {
      Reflect.deleteProperty(window, 'location')
    }
    document.body.innerHTML = ''
  }
}

/**
 * File-scoped reset: hash is the page truth source (`pageFromHash`), so a
 * `#/settings` left by a settings case must not send the next describe's login
 * to the settings page. Fresh stubs keep one case's failure from leaking.
 *
 * Re-arm happy-path stubs; a bare mockReset() leaves `vi.fn()` returning undefined.
 */
export function resetApiStubs(): void {
  mockedLogin.mockResolvedValue(undefined)
  mockedSetup.mockResolvedValue(undefined)
  mockedLogout.mockResolvedValue(undefined)
  mockedChangePassword.mockResolvedValue(undefined)
  mockedFetch.mockResolvedValue([])
  mockedFetchHome.mockResolvedValue({ pending: [], running: [], review: [], recent: [] })
  mockedFetchAgents.mockResolvedValue([])
  mockedFetchTokens.mockResolvedValue([])
  mockedFetchProjects.mockResolvedValue([])
  mockedFetchBindings.mockResolvedValue([])
  mockedCreateProject.mockResolvedValue({
    project_id: 'proj-new',
    name: '新项目',
    has_code: false,
    status: 'active',
    created_at: 1,
    archived_at: null,
  })
  mockedArchiveProject.mockResolvedValue({
    project_id: 'proj-new',
    name: '归档项目',
    has_code: false,
    status: 'archived',
    created_at: 1,
    archived_at: 2,
  })
  mockedRestoreProject.mockResolvedValue({
    project_id: 'proj-new',
    name: '还原项目',
    has_code: false,
    status: 'active',
    created_at: 1,
    archived_at: null,
  })
  mockedFetchTasks.mockResolvedValue([])
  mockedCreateTask.mockResolvedValue({
    task_id: 'task-new',
    project_id: 'proj-new',
    title: '新任务',
    prompt: '执行',
    done_when_description: '完成',
    state: 'pending',
    failure_reason: null,
    allowed_node_ids_json: '[]', allowed_agent_ids_json: '[]',
    created_at: 1,
    updated_at: 1,
  })
  mockedAssignTask.mockResolvedValue('exec-new')
  mockedRetryTask.mockResolvedValue('exec-retry')
  mockedUpdateTaskAllowLists.mockImplementation(async (taskId, request) => ({
    task_id: taskId,
    project_id: 'proj-1',
    title: '新任务',
    prompt: '执行',
    done_when_description: '完成',
    state: 'pending',
    failure_reason: null,
    allowed_node_ids_json: JSON.stringify(request.allowed_node_ids ?? []),
    allowed_agent_ids_json: JSON.stringify(request.allowed_agent_ids ?? []),
    created_at: 1,
    updated_at: 2,
  }))
  mockedFetchExecutions.mockResolvedValue([])
  mockedFetchSessions.mockResolvedValue([])
  mockedFetchSessionEvents.mockResolvedValue([])
  mockedFetchAgentSessions.mockResolvedValue([])
  mockedCreateSession.mockResolvedValue({ session_id: 'sess-new', accepted: true })
  mockedImportSession.mockResolvedValue({
    session_id: 'sess-imported',
    node_id: 'node-a',
    agent_id: 'agent-a',
    created_at: 1,
    updated_at: 2,
  })
  mockedSendPrompt.mockResolvedValue(undefined)
  mockedCancelSession.mockResolvedValue(undefined)
  mockedCreateToken.mockResolvedValue({ token_id: 'generated-id', token: 'generated-token' })
  mockedRevokeToken.mockResolvedValue(undefined)
  mockedRescanAgents.mockResolvedValue(undefined)
  mockedRenameDevice.mockResolvedValue(undefined)
  mockedProbe.mockResolvedValue(probe('unauthenticated'))
  mockedFetchProjectRepo.mockRejectedValue(new Error(REPO_NOT_CREATED_MESSAGE))
  mockedCreateProjectRepo.mockResolvedValue({
    repo_id: 'repo-1',
    project_id: 'proj-1',
    storage_path: '/data/repos/repo-1',
    default_branch: 'main',
    created_at: 1,
  })
  mockedFetchCredentials.mockResolvedValue([])
  mockedCreateCredential.mockResolvedValue({
    credential_id: 'cred-1',
    repo_id: 'repo-1',
    kind: 'token',
    username: 'acme-bot',
    fingerprint: 'ab12cd',
    created_at: 1,
  })
  mockedFetchRemotes.mockResolvedValue([])
  mockedCreateRemote.mockResolvedValue({
    remote_id: 'remote-1',
    repo_id: 'repo-1',
    name: 'origin',
    url: 'git@example.com:acme/widgets.git',
    policy: 'pull',
    is_push_default: false,
    is_pull_default: true,
    last_fetched_sha: null,
    divergence: null,
    suggestion: null,
    created_at: 1,
    updated_at: 1,
  })
  mockedFetchOutbox.mockResolvedValue([])
  mockedDeleteCredential.mockResolvedValue(undefined)
  mockedRequeueOutbox.mockResolvedValue({
    outbox_id: 'outbox-1',
    kind: 'sync_remote',
    project_id: 'proj-1',
    session_id: null,
    execution_id: null,
    payload_json: '{}',
    state: 'pending',
    attempts: 0,
    last_error: null,
    next_attempt_at: null,
    idempotency_key: 'k1',
  })
  mockedFetchTaskDiff.mockRejectedValue(new Error(TASK_NO_BRANCH_MESSAGE))
  mockedPushRemote.mockResolvedValue({ outbox_id: 'outbox-1', state: 'pending' })
}

/** Register the shared per-test reset. Call once at module top in each App test file. */
export function registerAppTestReset(): void {
  beforeEach(() => {
    window.location.hash = ''
    document.body.innerHTML = ''
    mockedLogin.mockReset()
    mockedSetup.mockReset()
    mockedLogout.mockReset()
    mockedChangePassword.mockReset()
    mockedFetch.mockReset()
    mockedFetchHome.mockReset()
    mockedFetchHome.mockResolvedValue({ pending: [], running: [], review: [], recent: [] })
    mockedPromoteSession.mockReset()
    mockedPromoteSession.mockResolvedValue(undefined)
    mockedDemoteSession.mockReset()
    mockedDemoteSession.mockResolvedValue(undefined)
    mockedFetchAgents.mockReset()
    mockedFetchTokens.mockReset()
    mockedFetchProjects.mockReset()
    mockedFetchProfiles.mockReset()
    mockedFetchProfiles.mockResolvedValue([])
    mockedFetchBindings.mockReset()
    mockedCreateProject.mockReset()
    mockedArchiveProject.mockReset()
    mockedRestoreProject.mockReset()
    mockedFetchTasks.mockReset()
    mockedCreateTask.mockReset()
    mockedAssignTask.mockReset()
    mockedRetryTask.mockReset()
    mockedUpdateTaskAllowLists.mockReset()
    mockedFetchExecutions.mockReset()
    mockedFetchSessions.mockReset()
    mockedFetchSessionEvents.mockReset()
    mockedFetchAgentSessions.mockReset()
    mockedCreateSession.mockReset()
    mockedImportSession.mockReset()
    mockedSendPrompt.mockReset()
    mockedCancelSession.mockReset()
    mockedCreateToken.mockReset()
    mockedRevokeToken.mockReset()
    mockedRescanAgents.mockReset()
    mockedRenameDevice.mockReset()
    mockedProbe.mockReset()
    mockedFetchProjectRepo.mockReset()
    mockedCreateProjectRepo.mockReset()
    mockedFetchCredentials.mockReset()
    mockedCreateCredential.mockReset()
    mockedFetchRemotes.mockReset()
    mockedCreateRemote.mockReset()
    mockedFetchOutbox.mockReset()
    mockedDeleteCredential.mockReset()
    mockedRequeueOutbox.mockReset()
    mockedFetchTaskDiff.mockReset()
    mockedPushRemote.mockReset()
    resetApiStubs()
  })
}
