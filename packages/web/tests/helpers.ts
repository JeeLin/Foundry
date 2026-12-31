import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { vi } from 'vitest'
import App from '../src/App.vue'
import type {
  PermissionRequestView,
  AdmissionToken,
  ApprovalRule,
  AuditRecord,
  ChatSession,
  Environment,
  HubSettings,
  ImportableSession,
  Notification,
  Preference,
  Provider,
  RuntimeNode,
  RuntimeRegistry,
  SessionEvent,
  SessionOptions,
  SessionStep,
  Skill,
  Project,
  GitPlatform,
  GitIssue,
} from '../src/api'


export class FakeWebSocket {
  static OPEN = 1
  static CLOSED = 3
  static instances: FakeWebSocket[] = []
  readyState = FakeWebSocket.OPEN
  binaryType = 'blob'
  onopen: ((event: Event) => void) | null = null
  onmessage: ((event: MessageEvent) => void) | null = null
  onclose: (() => void) | null = null
  sent: Array<string | Uint8Array> = []
  constructor(public url: string) {
    FakeWebSocket.instances.push(this)
    queueMicrotask(() => this.onopen?.({} as Event))
  }
  send(data: string | Uint8Array): void {
    this.sent.push(data)
  }
  close(): void {
    this.readyState = FakeWebSocket.CLOSED
    this.onclose?.()
  }
  emit(data: unknown): void {
    this.onmessage?.({ data } as MessageEvent)
  }
}

export function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } })
}

export type HubStore = {
  auth: { needs_setup: boolean; authenticated: boolean }
  environments: Environment[]
  resources?: Environment['resources']
  nodes: RuntimeNode[]
  sessions: ChatSession[]
  importable: ImportableSession[]
  projects: Project[]
  issues?: Record<string, GitIssue[]>
  gitPlatforms: GitPlatform[]
  providers: Provider[]
  skills: Skill[]
  preferences: Preference[]
  approvalRules: ApprovalRule[]
  notifications: Notification[]
  audit: AuditRecord[]
  registry: RuntimeRegistry[]
  tokens: AdmissionToken[]
  events: Record<string, SessionEvent[]>
  steps: Record<string, SessionStep[]>
  settings: HubSettings
  optionsOverride?: Partial<SessionOptions>
  permissions?: Record<string, PermissionRequestView>
  failPermissions?: boolean
}

export function sessionFixture(overrides: Partial<ChatSession> = {}): ChatSession {
  return {
    id: 's1',
    title: '修复慢查询',
    message: '帮我查慢查询',
    environment: 'work',
    agent: 'opencode',
    model_provider: 'Anthropic',
    model: 'claude-sonnet-4.5',
    project_id: 'p1',
    node: 'devbox',
    agent_session_id: 'agent-s1',
    work_dir: '',
    bypass: false,
    status: '在跑',
    created_at: 1_700_000_000,
    updated_at: 1_700_000_100,
    fd_flow: '',
    fd_step_current: '',
    fd_step_done: 0,
    fd_step_total: 0,
    base_commit: '',
    fd_work_branch: '',
    fd_node_id: '',
    fd_pr_url: '',
    fd_transfer_to: '',
    fd_merge_state: '',
    fd_switch_state: '',
    fd_issue_number: 0,
    fd_issue_url: '',
    fd_issue_title: '',
    archived: false,
    ...overrides,
  }
}

export function resourceFixture(id: number, name: string, overrides: Partial<Environment['resources'][number]> = {}) {
  return { id, environment: 'work', name, address: '127.0.0.1:3306', mcp: true, mode: '只读', fd_sensitive: false, fd_session_grants: '', fd_kind: 'SQL', fd_username: '', fd_credential_hint: '', fd_config: {}, fd_node: '', ...overrides }
}

export function makeStore(overrides: Partial<HubStore> = {}): HubStore {
  return {
    auth: { needs_setup: false, authenticated: true },
    environments: [
      { name: 'work', purpose: '日常环境', admission: '一次性令牌', resources: [resourceFixture(1, 'staging-mysql')], available_resources: [{ resource: resourceFixture(1, 'staging-mysql'), enabled: true }], next_resource_id: 2, nodes: ['devbox'], agents: ['opencode'] },
      { name: 'lab', purpose: '实验环境', admission: '一次性令牌', resources: [], available_resources: [], next_resource_id: 1, nodes: [], agents: [] },
    ],
    resources: [resourceFixture(1, 'staging-mysql')],
    nodes: [
      { name: 'devbox', fingerprint: 'fp-devbox', environment: 'work', status: '在线', last_seen: 1_700_000_000, agents: [{ id: 'opencode', name: 'opencode', status: '能用' }, { id: 'missing-agent', name: 'missing-agent', status: '没找到' }], tags: ['linux'], current: '', os: 'linux', arch: 'x86_64', hostname: 'devbox', version: '0.1.15' },
      { name: 'mac-mini', fingerprint: 'fp-mac', environment: 'lab', status: '离线', last_seen: 1_699_000_000, agents: [{ id: 'goose', name: 'goose', status: '起不来' }], tags: ['gpu'], current: '任务 #1', os: 'macos', arch: 'aarch64', hostname: 'mac-mini', version: '0.1.14' },
    ],
    sessions: [],
    importable: [],
    projects: [{ id: 'p1', name: 'Foundry', environments: ['work'], git_platform_id: '', git_repo: '', base_branch: 'main', defaults: { agent: '', provider: '', model: '', skills: '技能 3 项' }, merge_strategy: 'pr_manual', archived: false }],
    issues: {},
    gitPlatforms: [
      { id: 'g1', name: 'GitHub', kind: 'github', base_url: 'https://api.github.com', clone_protocol: 'https', credential_hint: 'ghp_…a91f' },
      { id: 'g2', name: '自建 GitLab', kind: 'gitlab', base_url: 'https://gitlab.example.com', clone_protocol: 'ssh', credential_hint: 'glpat-…7c20' },
    ],
    providers: [{ name: 'Anthropic', endpoint: 'https://api.anthropic.com', default_model: 'claude-sonnet-4.5', models: ['claude-sonnet-4.5', 'claude-opus-4'], credential_hint: 'sk-…', has_credential: true }],
    skills: [{ name: 'rust-review', body: '审 Rust' }],
    preferences: [{ id: 1, tag: 'bun', text: '用 bun 不用 npm' }],
    approvalRules: [{ id: 1, environment: 'work', action: 'write', condition: '', enabled: true }],
    notifications: [{ id: 1, kind: '完成', title: '会话已启动', meta: 'm', read: false }],
    audit: [{ id: 1, object: 's1', action: '会话创建', source: '页面', result: '成功', detail: '项目 demo', at: 1_700_000_000 }],
    registry: [{ id: 'opencode', name: 'opencode', version: '1.0', authMethods: [] }],
    tokens: [],
    events: {},
    steps: {},
    settings: { default_environment: 'work', last_choices: { agent: '', provider: '', model: '', project_id: '', node: '' } },
    ...overrides,
  }
}

export type CallRecord = { url: string; method: string; body: Record<string, unknown> }

export type MockOptions = {
  store?: HubStore
  /** Return a Response to override a request, or undefined to use the default handler. */
  intercept?: (url: URL, method: string, body: Record<string, unknown>) => Response | Promise<Response> | undefined | Promise<Response | undefined>
}

function pathOf(url: URL): string {
  return url.pathname
}

export function installHub(options: MockOptions = {}): { store: HubStore; calls: CallRecord[] } {
  FakeWebSocket.instances = []
  vi.stubGlobal('WebSocket', FakeWebSocket)
  const store = options.store ?? makeStore()
  const calls: CallRecord[] = []
  let nextToken = 10
  let nextAttachment = 1
  vi.stubGlobal('fetch', vi.fn(async (input: string | URL | Request, init?: NonNullable<Parameters<typeof fetch>[1]>) => {
    const rawUrl = typeof input === 'string' ? input : input instanceof URL ? input.toString() : input.url
    const url = new URL(rawUrl, 'http://localhost')
    const method = init?.method ?? 'GET'
    const body = init?.body instanceof FormData
      ? Object.fromEntries(init.body.entries())
      : init?.body ? JSON.parse(String(init.body)) as Record<string, unknown> : {}
    calls.push({ url: `${url.pathname}${url.search}`, method, body })

    const overridden = await options.intercept?.(url, method, body)
    if (overridden) return overridden

    const path = pathOf(url)
    const parts = path.split('/').filter(Boolean).map(decodeURIComponent)

    if (path === '/api/auth/state' && method === 'GET') return json(store.auth)
    if (path === '/api/auth/login' || path === '/api/auth/renew') {
      if (body.password !== 'right-password') return json({ error: '密码错误' }, 401)
      store.auth.authenticated = true
      return json({ ok: true })
    }
    if (path === '/api/auth/setup') {
      store.auth = { needs_setup: false, authenticated: true }
      return json({ ok: true })
    }
    if (path === '/api/auth/logout') {
      store.auth.authenticated = false
      return json({ ok: true })
    }

    if (parts[0] === 'api' && parts[1] === 'nodes' && parts[3] === 'logs' && method === 'GET') {
      const node = store.nodes.find((item) => item.name === parts[2])
      if (!node) return json({ error: 'node not found' }, 400)
      const lines = [`[INFO] ${node.name} joined hub`, `[INFO] ${node.name} heartbeat ok`, `[WARN] ${node.name} scan retry`]
      const offset = Number(url.searchParams.get('offset') ?? 0)
      const limit = Number(url.searchParams.get('limit') ?? 200)
      const end = Math.max(lines.length - offset, 0)
      const start = Math.max(end - limit, 0)
      return json({ node: node.name, lines: lines.slice(start, end), total: lines.length, offset, limit, has_more: start > 0 })
    }
    if (parts[0] === 'api' && parts[1] === 'nodes' && parts[3] === 'activity' && method === 'GET') {
      const node = store.nodes.find((item) => item.name === parts[2])
      if (!node) return json({ error: 'node not found' }, 400)
      return json({
        node: node.name,
        items: [
          { id: 2, kind: 'git_sync', status: '失败', result: 'fetch failed', created_at: 1700000002, updated_at: 1700000003 },
          { id: 1, kind: 'start_session', status: '完成', result: '', created_at: 1700000000, updated_at: 1700000001 },
        ],
      })
    }
    if (path === '/api/nodes' && method === 'GET') return json(store.nodes)
    if (path === '/api/nodes/tokens' && method === 'GET') return json(store.tokens)
    if (path === '/api/nodes/tokens' && method === 'POST') {
      const environment = String(body.environment ?? '')
      const token: AdmissionToken = { id: nextToken++, token: `fd_ad_${nextToken}`, environment, revoked: false, used: false }
      store.tokens = store.tokens.map((t) => (t.environment === environment ? { ...t, revoked: true } : t)).concat(token)
      return json(token)
    }
    if (path === '/api/nodes/tokens/revoke' && method === 'POST') {
      store.tokens = store.tokens.map((t) => (t.id === body.id ? { ...t, revoked: true } : t))
      return json({ ok: true })
    }
    if (path === '/api/registry' && method === 'GET') return json(store.registry)
    if (path === '/api/registry/refresh') return json({ ok: true, count: store.registry.length })
    if (path === '/api/registry/scan') return json({ ok: true })
    if (path === '/api/registry/bin') return json({ ok: true })
    if (path === '/api/notifications' && method === 'GET') return json(store.notifications)
    if (path === '/api/notifications/read-all') {
      store.notifications = store.notifications.map((n) => ({ ...n, read: true }))
      return json({ ok: true })
    }
    if (path === '/api/audit' && method === 'GET') return json(store.audit)

    if (path === '/api/session-options') {
      const preview = store.optionsOverride?.preview ?? {
        environment: store.settings.default_environment || 'work',
        node: 'devbox',
        candidates: ['devbox'],
        defaults: '',
        project_id: '',
        project_name: '',
        git_repo: '',
        base_branch: '',
        branch_prefix: '',
        can_submit: true,
        reason: '',
      }
      return json({
        agents: ['opencode'],
        environments: store.environments.map((env) => env.name),
        providers: store.providers,
        projects: store.projects.map((p) => ({ id: p.id, name: p.name, environments: p.environments, defaults_text: [p.defaults.agent, p.defaults.provider, p.defaults.model, p.defaults.skills ? `技能 ${p.defaults.skills}` : ''].filter(Boolean).join(' · '), git_repo: p.git_repo, base_branch: p.base_branch })),
        nodes: store.nodes,
        default_environment: store.settings.default_environment,
        last_choices: store.settings.last_choices,
        preview,
        ...store.optionsOverride,
      })
    }
    if (path === '/api/sessions' && method === 'GET') {
      const archivedProjects = new Set(store.projects.filter((project) => project.archived).map((project) => project.id))
      const includeArchived = url.searchParams.get('include_archived') === '1'
      return json(store.sessions.filter((session) => (includeArchived || !session.archived) && (!session.project_id || !archivedProjects.has(session.project_id))))
    }
    if (path === '/api/sessions/importable' && method === 'GET') return json(store.importable)
    if (path === '/api/sessions/import' && method === 'POST') {
      const item = store.importable.find((row) => row.id === body.session_id && row.node === body.node)
      if (!item) return json({ error: '节点没有找到这个会话' }, 400)
      const imported = sessionFixture({
        id: `imported-${store.sessions.length + 1}`,
        title: item.title,
        message: '',
        environment: item.environment,
        agent: item.agent,
        model_provider: '',
        model: '',
        project_id: '',
        node: item.node,
        agent_session_id: item.id,
        status: '待验收',
        updated_at: item.updated_at,
      })
      store.importable = store.importable.filter((row) => !(row.id === item.id && row.node === item.node))
      store.sessions = [imported, ...store.sessions]
      return json(imported)
    }
    if (path === '/api/attachments' && method === 'POST') {
      const file = body.file instanceof File ? body.file : null
      return json({
        id: `att-${nextAttachment++}`,
        name: file?.name ?? 'file',
        mime: file?.type ?? 'text/plain',
        size: file?.size ?? 0,
      })
    }
    if (parts[0] === 'api' && parts[1] === 'sessions' && parts[3] === 'attachments' && method === 'POST') {
      const found = store.sessions.find((row) => row.id === parts[2])
      if (!found) return json({ error: '会话不存在' }, 400)
      const file = body.file instanceof File ? body.file : null
      return json({
        id: `att-${nextAttachment++}`,
        name: file?.name ?? 'file',
        mime: file?.type ?? 'text/plain',
        size: file?.size ?? 0,
      })
    }
    if (path === '/api/sessions' && method === 'POST') {
      const issueNumber = Number(body.issue_number ?? 0)
      const issue = issueNumber
        ? (store.issues?.[String(body.project_id ?? '')] ?? []).find((row) => row.number === issueNumber)
        : undefined
      const rawMessage = String(body.message ?? '')
      const message = issue && !rawMessage.trim()
        ? `处理 issue #${issue.number}: ${issue.title}\n${issue.url}${issue.body.trim() ? `\n\n${issue.body.trim()}` : ''}`
        : rawMessage
      const title = body.title ? String(body.title) : issue ? `#${issue.number} ${issue.title}` : message.slice(0, 30)
      const created = sessionFixture({
        id: `s${store.sessions.length + 1}`,
        title,
        message,
        agent: String(body.agent ?? '') || 'opencode',
        model_provider: String(body.provider ?? ''),
        model: String(body.model ?? ''),
        project_id: String(body.project_id ?? ''),
        environment: String(body.environment ?? '') || 'work',
        node: String(body.node ?? '') || 'devbox',
        fd_issue_number: issue?.number ?? 0,
        fd_issue_url: issue?.url ?? '',
        fd_issue_title: issue?.title ?? '',
      })
      const attachmentIds = Array.isArray(body.attachments) ? body.attachments.map(String) : []
      const event: SessionEvent = {
        id: 1,
        session_id: created.id,
        kind: 'user',
        body: message || (attachmentIds.length ? '（已发送附件）' : ''),
        tool_name: attachmentIds.length ? 'fd.attachments' : '',
        tool_detail: attachmentIds.length ? `附件 ${attachmentIds.length} 个` : '',
        diff: '',
        created_at: created.created_at,
      }
      store.events[created.id] = [event]
      store.sessions = [created, ...store.sessions]
      return json({ session: created, event })
    }
    if (path === '/api/sessions/resume' && method === 'POST') {
      const target = String(body.session_id ?? '')
      const found = store.sessions.find((row) => row.id === target || row.agent_session_id === target)
      if (found) found.status = '在跑'
      return json({ ok: true })
    }
    if (parts[0] === 'api' && parts[1] === 'sessions' && parts[3] === 'permission') {
      const found = store.permissions?.[parts[2]] ?? null
      if (method === 'GET') return json(found)
      const decision = String(body.decision ?? '')
      const statusMap: Record<string, string> = { approve_once: '已批准', allow_session: '本会话允许此类', deny: '已拒绝' }
      const status = statusMap[decision] ?? '已批准'
      const s = store.sessions.find((row) => row.id === parts[2])
      if (s) s.status = '待验收'
      const result = found ? { ...found, status, decision } : { request_id: 'r1', session_id: parts[2], title: 't', tool_name: 'bash', options: [], status, decision, auto: false }
      if (store.permissions) delete store.permissions[parts[2]]
      store.events[parts[2]] = [...(store.events[parts[2]] ?? []), { id: 99, session_id: parts[2], kind: 'warn', body: `${status}：t`, tool_name: '', tool_detail: '', diff: '', created_at: 1700000001 }]
      return json(result)
    }
    if (parts[0] === 'api' && parts[1] === 'sessions' && parts[3] === 'bypass' && method === 'POST') {
      const s = store.sessions.find((row) => row.id === parts[2])
      if (!s) return json({ error: '会话不存在' }, 400)
      s.bypass = Boolean(body.enabled)
      store.events[parts[2]] = [...(store.events[parts[2]] ?? []), { id: 100, session_id: parts[2], kind: 'warn', body: s.bypass ? '已开启 bypass：权限自动放行' : '已关闭 bypass：恢复需要批准', tool_name: '', tool_detail: '', diff: '', created_at: 1700000002 }]
      return json({ ok: true })
    }
    if (parts[0] === 'api' && parts[1] === 'sessions' && parts[3] === 'switch-model' && method === 'POST') {
      const found = store.sessions.find((row) => row.id === parts[2])
      if (!found) return json({ error: '会话不存在' }, 400)
      if (found.status === '在跑' || found.fd_switch_state) return json({ error: '会话正在运行，不能切换模型' }, 400)
      found.fd_switch_state = '切换模型'
      found.model = String(body.model ?? found.model)
      found.model_provider = String(body.provider ?? found.model_provider)
      return json({ ok: true })
    }
    if (parts[0] === 'api' && parts[1] === 'sessions' && parts[3] === 'switch-agent' && method === 'POST') {
      const found = store.sessions.find((row) => row.id === parts[2])
      if (!found) return json({ error: '会话不存在' }, 400)
      if (found.status === '在跑' || found.fd_switch_state) return json({ error: '会话正在运行，不能切换 agent' }, 400)
      found.fd_switch_state = '切换 agent'
      return json({ ok: true })
    }
    if (parts[0] === 'api' && parts[1] === 'sessions' && parts[3] === 'handoff' && method === 'POST') {
      const old = store.sessions.find((row) => row.id === parts[2])
      if (!old) return json({ error: '会话不存在' }, 400)
      const created = sessionFixture({ id: `h${store.sessions.length + 1}`, title: `${old.title} · 续自 #${old.id.slice(0, 8)}`, message: String(body.message ?? ''), project_id: String(body.project_id ?? ''), node: String(body.node ?? ''), fd_node_id: String(body.node ?? '') })
      store.sessions = [created, ...store.sessions]
      old.fd_transfer_to = created.id
      const event = { id: 300, session_id: created.id, kind: 'user', body: created.message, tool_name: '', tool_detail: '', diff: '', created_at: 1700000300 }
      store.events[created.id] = [event]
      return json({ session: created, event })
    }
    if (parts[0] === 'api' && parts[1] === 'sessions' && parts[3] === 'sync-branch' && method === 'POST') {
      const found = store.sessions.find((row) => row.id === parts[2])
      return found ? json(found) : json({ error: '会话不存在' }, 400)
    }
    if (parts[0] === 'api' && parts[1] === 'sessions' && parts[3] === 'merge' && method === 'POST') {
      const found = store.sessions.find((row) => row.id === parts[2])
      return found ? json(found) : json({ error: '会话不存在' }, 400)
    }
    if (parts[0] === 'api' && parts[1] === 'sessions' && parts[3] === 'cleanup-worktree' && method === 'POST') {
      const found = store.sessions.find((row) => row.id === parts[2])
      return found ? json(found) : json({ error: '会话不存在' }, 400)
    }
    if (parts[0] === 'api' && parts[1] === 'sessions' && parts[3] === 'steps' && method === 'GET') {
      return json(store.steps[parts[2]] ?? [])
    }
    if (parts[0] === 'api' && parts[1] === 'sessions' && parts[3] === 'events') {
      return json(store.events[parts[2]] ?? [])
    }

    if (path === '/api/environments' && method === 'GET') return json(store.environments)
    if (path === '/api/environments' && method === 'POST') {
      const env: Environment = { name: String(body.name), purpose: String(body.purpose ?? ''), admission: String(body.admission ?? '一次性令牌'), resources: [], available_resources: [], next_resource_id: 1, nodes: [], agents: [] }
      store.environments = [...store.environments, env]
      return json(env)
    }
    if (parts[1] === 'environments' && parts.length === 3 && method === 'DELETE') {
      store.environments = store.environments.filter((env) => env.name !== parts[2])
      return json({ ok: true })
    }
    if (parts[1] === 'environments' && parts[3] === 'available-resources' && parts.length === 4 && method === 'PUT') {
      const env = store.environments.find((e) => e.name === parts[2])
      if (!env) return json({ error: 'environment not found' }, 400)
      const ids = new Set(Array.isArray(body.resource_ids) ? body.resource_ids.map(Number) : [])
      env.available_resources = env.available_resources.map((item) => ({ ...item, enabled: ids.has(item.resource.id) }))
      env.resources = env.available_resources.filter((item) => item.enabled).map((item) => item.resource)
      return json(env.available_resources)
    }
    if (parts[1] === 'environments' && parts[3] === 'available-resources' && parts.length === 4 && method === 'GET') {
      const env = store.environments.find((e) => e.name === parts[2])
      return env ? json(env.available_resources) : json({ error: 'environment not found' }, 400)
    }
    if (path === '/api/resources' && method === 'GET') {
      const byId = new Map<number, Environment['resources'][number]>()
      for (const env of store.environments) {
        for (const resource of env.resources) byId.set(resource.id, { ...resource, environment: resource.environment || env.name })
      }
      for (const resource of store.resources ?? []) byId.set(resource.id, resource)
      return json([...byId.values()])
    }
    if (path === '/api/resources' && method === 'POST') {
      const input = body as Record<string, unknown>
      const secret = typeof input.fd_credential_ref === 'string' ? input.fd_credential_ref.trim() : ''
      delete input.fd_credential_ref
      const environment = typeof input.environment === 'string' ? input.environment : ''
      const knownIds = [
        ...(store.resources ?? []).map((item) => item.id),
        ...store.environments.flatMap((item) => item.resources.map((resource) => resource.id)),
      ]
      const resource = {
        ...resourceFixture(Math.max(0, ...knownIds) + 1, String(body.name)),
        ...input,
        environment,
        fd_credential_hint: secret ? `${secret.slice(0, 3)}… 已保存` : '',
      } as Environment['resources'][number]
      store.resources = [...(store.resources ?? []), resource]
      const env = store.environments.find((e) => e.name === environment)
      if (!environment) {
        for (const item of store.environments) {
          if (!item.available_resources.some((entry) => entry.resource.id === resource.id)) item.available_resources = [...item.available_resources, { resource, enabled: true }]
          if (!item.resources.some((entry) => entry.id === resource.id)) item.resources = [...item.resources, resource]
        }
      } else if (env) {
        env.available_resources = [...env.available_resources, { resource, enabled: true }]
        env.resources = [...env.resources, resource]
        env.next_resource_id += 1
      }
      return json(resource)
    }
    if (parts[0] === 'api' && parts[1] === 'resources' && parts.length === 3 && method === 'PUT') {
      const id = Number(parts[2])
      const existing = (store.resources ?? []).find((resource) => resource.id === id)
        ?? store.environments.flatMap((env) => env.resources).find((resource) => resource.id === id)
      if (!existing) return json({ error: '资源不存在' }, 400)
      const input = body as Record<string, unknown>
      const secret = typeof input.fd_credential_ref === 'string' ? input.fd_credential_ref.trim() : ''
      delete input.fd_credential_ref
      const updated = {
        ...existing,
        ...input,
        id,
        fd_credential_hint: secret ? `${secret.slice(0, 3)}… 已保存` : existing.fd_credential_hint,
      } as Environment['resources'][number]
      store.resources = (store.resources ?? []).map((resource) => (resource.id === id ? updated : resource))
      for (const env of store.environments) {
        env.resources = env.resources.map((resource) => (resource.id === id ? updated : resource))
        env.available_resources = env.available_resources.map((item) => (item.resource.id === id ? { ...item, resource: updated } : item))
      }
      return json(updated)
    }
    if (parts[0] === 'api' && parts[1] === 'resources' && parts.length === 3 && method === 'DELETE') {
      const id = Number(parts[2])
      store.resources = (store.resources ?? []).filter((resource) => resource.id !== id)
      for (const env of store.environments) {
        env.resources = env.resources.filter((resource) => resource.id !== id)
        env.available_resources = env.available_resources.filter((item) => item.resource.id !== id)
      }
      return json({ ok: true })
    }
    if (parts[0] === 'api' && parts[1] === 'sessions' && parts[3] === 'resources' && parts[5] === 'grant' && method === 'POST') {
      const session = store.sessions.find((row) => row.id === parts[2])
      const env = store.environments.find((item) => item.name === session?.environment)
      const found = env?.resources.find((item) => item.id === Number(parts[4]))
      if (!found) return json({ error: '资源不存在' }, 400)
      const grants = found.fd_session_grants.split(',').map((item) => item.trim()).filter(Boolean)
      if (!grants.includes(parts[2])) grants.push(parts[2])
      const updated = { ...found, fd_session_grants: grants.join(',') }
      env!.resources = env!.resources.map((item) => (item.id === updated.id ? updated : item))
      return json(updated)
    }
    if (parts[1] === 'environments' && parts[3] === 'resources' && parts[5] === 'workbench' && method === 'GET') {
      const env = store.environments.find((e) => e.name === parts[2])
      const found = env?.resources.find((r) => r.id === Number(parts[4]))
      if (!found) return json({ error: 'resource not found' }, 400)
      return json({
        fd_username: found.fd_username,
        fd_credential_hint: found.fd_credential_hint,
        fd_credential_ready: Boolean(found.fd_credential_hint),
        fd_kind: found.fd_kind,
        fd_config: found.fd_config,
        fd_node: found.fd_node,
        fd_node_online: true,
      })
    }
    if (path === '/api/workbench/open' && method === 'POST') {
      const env = store.environments.find((e) => e.name === body.environment)
      const found = env?.resources.find((r) => r.id === Number(body.resource_id))
      if (!found) return json({ error: 'resource not found' }, 400)
      return json({ channel_id: `ch-${found.id}`, kind: found.fd_kind, node: String(body.node || store.nodes.find((n) => n.environment === env?.name)?.name || 'devbox') })
    }
    if (path === '/api/workbench/close' && method === 'POST') return json({ ok: true })
    if (path === '/api/workbench/sql/query' && method === 'POST') {
      return json({ columns: ['id', 'name'], rows: [[1, 'alpha'], [2, null]], affected_rows: 0, truncated: false })
    }
    if (path === '/api/workbench/s3/objects' && method === 'GET') {
      const token = url.searchParams.get('token') ?? ''
      if (token) {
        return json({ objects: [{ key: 'more.md', size: 1, modified_at: '2026-12-24', is_dir: false }], truncated: false, next_token: '' })
      }
      return json({ objects: [{ key: `${url.searchParams.get('prefix') ?? ''}notes.md`, size: 2048, modified_at: '2026-12-24', is_dir: false }], truncated: true, next_token: 'page-2' })
    }
    if (path === '/api/workbench/s3/download' && method === 'GET') {
      return new Response(new Blob(['file-bytes']), { status: 200 })
    }
    if (path === '/api/workbench/sftp/list' && method === 'POST') {
      return json({ objects: [{ key: '/etc/hosts', name: 'hosts', size: 1024, modified_at: 1_700_000_000, is_dir: false }, { key: '/etc/ssh', name: 'ssh', size: 0, modified_at: null, is_dir: true }] })
    }
    if (path === '/api/workbench/sftp/download' && method === 'POST') return json({ data: btoa('hello') })
    if (path === '/api/workbench/sftp/upload' && method === 'POST') return json({ ok: true })
    if (path === '/api/workbench/redis/keys' && method === 'POST') return json({ keys: ['user:1', 'session:2'], truncated: false })
    if (path === '/api/workbench/redis/get' && method === 'POST') return json({ key: String(body.key), kind: 'string', value: 'value' })

    if (path === '/api/projects' && method === 'GET') return json(store.projects)
    if (path === '/api/projects' && method === 'POST') {
      const project: Project = {
        id: `p${store.projects.length + 1}`,
        name: String(body.name ?? ''),
        environments: Array.isArray(body.environments) ? body.environments.map(String) : [],
        git_platform_id: String(body.git_platform_id ?? ''),
        git_repo: String(body.git_repo ?? ''),
        base_branch: String(body.base_branch ?? 'main'),
        defaults: (body.defaults as Project['defaults']) ?? { agent: '', provider: '', model: '', skills: '' },
        merge_strategy: String(body.merge_strategy ?? 'pr_manual'),
        archived: false,
      }
      store.projects = [...store.projects, project]
      return json(project)
    }
    if (parts[0] === 'api' && parts[1] === 'sessions' && parts[3] === 'complete' && method === 'POST') {
      const s = store.sessions.find((row) => row.id === parts[2])
      if (!s) return json({ error: '会话不存在' }, 400)
      s.status = '已完成'
      store.events[parts[2]] = [...(store.events[parts[2]] ?? []), { id: 101, session_id: parts[2], kind: 'tool', body: '标记完成', tool_name: 'fd.status', tool_detail: '', diff: '', created_at: 1700000003 }]
      return json(s)
    }
    if (parts[0] === 'api' && parts[1] === 'sessions' && parts[3] === 'archive' && method === 'POST') {
      const s = store.sessions.find((row) => row.id === parts[2])
      if (!s) return json({ error: '会话不存在' }, 400)
      if (s.status === '在跑' || s.status === '等你决定') return json({ error: '会话正在执行或有待处理权限，请等待本轮完成后再操作' }, 400)
      s.archived = true
      return json(s)
    }
    if (parts[0] === 'api' && parts[1] === 'sessions' && parts[3] === 'restore' && method === 'POST') {
      const s = store.sessions.find((row) => row.id === parts[2])
      if (!s) return json({ error: '会话不存在' }, 400)
      s.archived = false
      return json(s)
    }
    if (parts[0] === 'api' && parts[1] === 'sessions' && parts.length === 3 && method === 'DELETE') {
      const s = store.sessions.find((row) => row.id === parts[2])
      if (!s) return json({ error: '会话不存在' }, 400)
      if (!s.archived) return json({ error: '请先归档会话再删除' }, 400)
      store.sessions = store.sessions.filter((row) => row.id !== parts[2])
      delete store.events[parts[2]]
      delete store.steps[parts[2]]
      return json({ ok: true })
    }
    if (parts[1] === 'projects' && parts.length === 4 && parts[3] === 'archive' && method === 'POST') {
      const found = store.projects.find((p) => p.id === parts[2])
      if (!found) return json({ error: '项目不存在' }, 400)
      found.archived = true
      return json(found)
    }
    if (parts[1] === 'projects' && parts.length === 4 && parts[3] === 'restore' && method === 'POST') {
      const found = store.projects.find((p) => p.id === parts[2])
      if (!found) return json({ error: '项目不存在' }, 400)
      found.archived = false
      return json(found)
    }
    if (parts[1] === 'projects' && parts.length === 4 && parts[3] === 'issues' && method === 'GET') {
      return json(store.issues?.[parts[2]] ?? [])
    }
    if (parts[1] === 'projects' && parts.length === 3 && method === 'GET') {
      const found = store.projects.find((p) => p.id === parts[2])
      return found ? json(found) : json({ error: '项目不存在' }, 400)
    }
    if (parts[1] === 'projects' && parts.length === 3 && method === 'PUT') {
      const found = store.projects.find((p) => p.id === parts[2])
      if (!found) return json({ error: '项目不存在' }, 400)
      const updated = { ...found, ...body, id: found.id } as Project
      store.projects = store.projects.map((p) => (p.id === found.id ? updated : p))
      return json(updated)
    }
    if (parts[1] === 'projects' && parts[3] === 'archive' && method === 'POST') {
      const found = store.projects.find((p) => p.id === parts[2])
      if (!found) return json({ error: '项目不存在' }, 400)
      found.archived = true
      return json(found)
    }
    if (parts[1] === 'projects' && parts[3] === 'restore' && method === 'POST') {
      const found = store.projects.find((p) => p.id === parts[2])
      if (!found) return json({ error: '项目不存在' }, 400)
      found.archived = false
      return json(found)
    }
    if (parts[1] === 'sessions' && parts[3] === 'complete' && method === 'POST') {
      const found = store.sessions.find((s) => s.id === parts[2])
      if (!found) return json({ error: '会话不存在' }, 400)
      found.status = '已完成'
      return json(found)
    }

    if (path === '/api/git-platforms/oauth/start' && method === 'POST') {
      return json({ authorize_url: `https://${String(body.kind ?? 'github')}.example/oauth/authorize?state=test-state` })
    }
    if (path === '/api/git-platforms' && method === 'GET') return json(store.gitPlatforms)
    if (path === '/api/git-platforms' && method === 'POST') {
      const row: GitPlatform = {
        id: `g${store.gitPlatforms.length + 1}`,
        name: String(body.name ?? ''),
        kind: String(body.kind ?? 'github'),
        base_url: String(body.base_url ?? ''),
        clone_protocol: String(body.clone_protocol ?? 'https'),
        credential_hint: body.credential ? 'tok-…masked' : '',
      }
      store.gitPlatforms = [...store.gitPlatforms, row]
      return json(row)
    }
    if (parts[1] === 'git-platforms' && parts.length === 3 && method === 'PUT') {
      const prev = store.gitPlatforms.find((row) => row.id === parts[2])
      if (!prev) return json({ error: 'Git 平台不存在' }, 400)
      const updated: GitPlatform = {
        ...prev,
        name: String(body.name ?? prev.name),
        kind: String(body.kind ?? prev.kind),
        base_url: String(body.base_url ?? prev.base_url),
        clone_protocol: String(body.clone_protocol ?? prev.clone_protocol),
        credential_hint: body.credential ? 'tok-…masked' : prev.credential_hint,
      }
      store.gitPlatforms = store.gitPlatforms.map((row) => (row.id === prev.id ? updated : row))
      return json(updated)
    }
    if (parts[1] === 'git-platforms' && parts.length === 3 && method === 'DELETE') {
      store.gitPlatforms = store.gitPlatforms.filter((row) => row.id !== parts[2])
      return json({ ok: true })
    }

    if (path === '/api/providers' && method === 'GET') return json(store.providers)
    if (path === '/api/providers' && method === 'POST') {
      const row: Provider = {
        name: String(body.name),
        endpoint: String(body.endpoint ?? ''),
        default_model: String(body.default_model ?? ''),
        models: Array.isArray(body.models) ? body.models.map(String) : [],
        credential_hint: body.credential ? 'sk-…' : '',
        has_credential: Boolean(body.credential),
      }
      store.providers = [...store.providers, row]
      return json(row)
    }
    if (parts[1] === 'providers' && parts.length === 3 && method === 'PUT') {
      const prev = store.providers.find((p) => p.name === parts[2])
      const updated: Provider = {
        name: parts[2],
        endpoint: String(body.endpoint ?? ''),
        default_model: String(body.default_model ?? ''),
        models: Array.isArray(body.models) ? body.models.map(String) : [],
        credential_hint: prev?.credential_hint ?? '',
        has_credential: prev?.has_credential ?? false,
      }
      if (body.credential) {
        updated.has_credential = true
        updated.credential_hint = 'sk-…'
      }
      store.providers = store.providers.map((p) => (p.name === parts[2] ? updated : p))
      return json(updated)
    }
    if (parts[1] === 'providers' && parts.length === 3 && method === 'DELETE') {
      store.providers = store.providers.filter((p) => p.name !== parts[2])
      return json({ ok: true })
    }

    if (path === '/api/skills' && method === 'GET') return json(store.skills)
    if (path === '/api/skills' && method === 'POST') {
      store.skills = [...store.skills, body as unknown as Skill]
      return json(body)
    }
    if (parts[1] === 'skills' && parts.length === 3 && method === 'PUT') {
      store.skills = store.skills.map((s) => (s.name === parts[2] ? { ...body, name: parts[2] } as Skill : s))
      return json({ ...body, name: parts[2] })
    }
    if (parts[1] === 'skills' && parts.length === 3 && method === 'DELETE') {
      store.skills = store.skills.filter((s) => s.name !== parts[2])
      return json({ ok: true })
    }

    if (path === '/api/preferences' && method === 'GET') return json(store.preferences)
    if (path === '/api/preferences' && method === 'POST') {
      const row: Preference = { id: store.preferences.length + 1, tag: String(body.tag ?? ''), text: String(body.text ?? '') }
      store.preferences = [...store.preferences, row]
      return json(row)
    }
    if (parts[1] === 'preferences' && parts.length === 3 && method === 'PUT') {
      store.preferences = store.preferences.map((p) => (p.id === Number(parts[2]) ? { ...p, tag: String(body.tag ?? ''), text: String(body.text ?? '') } : p))
      return json(body)
    }
    if (parts[1] === 'preferences' && parts.length === 3 && method === 'DELETE') {
      store.preferences = store.preferences.filter((p) => p.id !== Number(parts[2]))
      return json({ ok: true })
    }

    if (path === '/api/approval-rules' && method === 'GET') return json(store.approvalRules)
    if (path === '/api/settings' && method === 'GET') return json(store.settings)
    if (path === '/api/settings' && method === 'PUT') {
      store.settings = { ...store.settings, default_environment: String(body.default_environment ?? '') }
      return json(store.settings)
    }
    return json({ error: `unhandled ${method} ${path}` }, 500)
  }))
  return { store, calls }
}

export async function mountApp(): Promise<VueWrapper> {
  const wrapper = mount(App, { attachTo: document.body })
  await flushPromises()
  return wrapper
}

export async function clickTest(wrapper: VueWrapper, selector: string): Promise<void> {
  await wrapper.get(selector).trigger('click')
  await flushPromises()
}

export function resetDom(): void {
  document.body.innerHTML = ''
  document.documentElement.dataset.theme = ''
}
