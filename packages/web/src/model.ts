export const TASK_RUNNING = '在跑'
export const TASK_FAILED = '失败'

/// Task statuses in board order; the board, the stats and the task views all
/// use this list instead of repeating status strings.
export const taskStatuses = ['待办', TASK_RUNNING, '等你决定', '待验收', TASK_FAILED, '完成'] as const

/// Runtime words the Hub sends for nodes and environment sync.
export const NODE_ONLINE = '在线'
export const SYNC_PENDING = '待同步' 

/// Domain values shared by the API defaults, the app state and the views.
export const AUTO_AGENT = '自动选择'
export const ADMISSION_ONE_TIME = '一次性令牌'
export const ADMISSION_MANUAL = '手动批准'
export const DEFAULT_RESOURCE_KIND = 'SSH'
/// How long a half-typed chord such as `g` waits for its second key.
export const CHORD_MS = 1200
export const MCP_READ_ONLY = '只读'
export const MCP_READ_WRITE = '可写'
export const TASK_ACTION_REASSIGN = '换节点重派'
export const TASK_ACTION_RERUN = '改任务再跑'
export const TASK_ACTION_MERGE = '合入'
export const TASK_DECISION_APPROVE = '审批'
export const TASK_DECISION_REJECT = '拒绝'

/// How a tab's resource kind is rendered: SQL editor, terminal, or agent chat.
export type PaneKind = 'sql' | 'terminal' | 'agent'
export const resourceKinds = [DEFAULT_RESOURCE_KIND, 'SQL', 'MySQL', 'Redis', 'S3', 'Files'] as const
const paneKinds: Record<typeof resourceKinds[number], PaneKind> = {
  SSH: 'terminal',
  SQL: 'sql',
  MySQL: 'sql',
  Redis: 'terminal',
  S3: 'terminal',
  Files: 'terminal',
}
export function paneKind(kind: string | undefined): PaneKind {
  return kind && kind in paneKinds ? paneKinds[kind as typeof resourceKinds[number]] : 'agent'
}

export type ViewName =
  | 'workspace'
  | 'projects'
  | 'environments'
  | 'sessions'
  | 'task'
  | 'notifications'
  | 'audit'
  | 'settings'
  | 'registry'

export const pageRoutes: Record<ViewName, string> = {
  workspace: '工作区',
  projects: '项目',
  environments: '环境',
  sessions: '最近会话',
  task: '任务',
  notifications: '通知',
  audit: '审计日志',
  settings: '设置',
  registry: 'Agent 注册表',
}
export function formatTimestamp(at: number): string {
  const date = new Date(at * 1000)
  const pad = (value: number): string => String(value).padStart(2, '0')
  return `${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}`
}
export const shortcutKeys = [
  { keys: '⌘K / Ctrl+K', action: '命令面板', note: '跳项目 / 找任务 / 开资源 / 新建' },
  { keys: '?', action: '快捷键列表', note: '当前弹窗；输入框内不触发' },
  { keys: 'Esc', action: '关闭浮层', note: '表单 / 确认 / token 续期 / 命令面板 / 菜单' },
  { keys: 'g w / g s', action: '工作区', note: '默认单 pane' },
  { keys: 'g p', action: '项目', note: '项目看板' },
  { keys: 'g e', action: '环境', note: '环境是最大管理项' },
  { keys: 'g n', action: '通知', note: '审批 / 完成 / 失败' },
  { keys: 'n p / n e / n r', action: '新建项目 / 环境 / 资源', note: '资源在所选环境下创建' },
  { keys: 'r ssh / r sql', action: '打开资源', note: '同一资源可多开' },
] as const

export function routeForCommand(command: string): ViewName | null {
  const map: Record<string, ViewName> = {
    'g w': 'workspace',
    'g s': 'workspace',
    'g p': 'projects',
    'g e': 'environments',
    'g n': 'notifications',
  }
  return map[command] ?? null
}

export function validatePassword(password: string, confirm: string): string | null {
  if (password.length < 8) return '密码至少 8 位'
  if (password !== confirm) return '两次密码不一致'
  return null
}

/** First task id in a comma-separated grant list; the Hub stores grants as `a,b,c`. */
export function firstGrant(raw: string | undefined): string {
  return raw?.split(',')[0]?.trim() || ''
}
