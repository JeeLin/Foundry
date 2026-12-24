export const SESSION_RUNNING = '在跑'
export const SESSION_PENDING_DECISION = '等你决定'
export const SESSION_FAILED = '失败'
export const SESSION_DONE = '完成'

export const NODE_ONLINE = '在线'
export const NODE_OFFLINE = '离线'
export const PROBE_READY = '能用'
export const NODE_AUTO = '自动'
export const ADMISSION_ONE_TIME = '一次性令牌'
export const CHORD_MS = 1200

export const MCP_READ_ONLY = '只读'
export const DEFAULT_RESOURCE_KIND = 'SSH'
export const resourceKinds = [DEFAULT_RESOURCE_KIND, 'SQL', 'MySQL', 'Redis', 'S3'] as const

export type ViewName =
  | 'chat'
  | 'conversation'
  | 'inbox'
  | 'tags'
  | 'environments'
  | 'resources'
  | 'workbench'
  | 'nodes'
  | 'providers'
  | 'skills'
  | 'settings'
  | 'audit'
  | 'sessions'

export const viewNames: ViewName[] = ['chat', 'conversation', 'inbox', 'tags', 'environments', 'resources', 'workbench', 'nodes', 'providers', 'skills', 'settings', 'audit', 'sessions']

export const pageRoutes: Record<ViewName, string> = {
  chat: '新对话',
  conversation: '会话详情',
  inbox: '收件箱',
  tags: '标签',
  environments: '环境',
  resources: '资源 / MCP',
  workbench: '资源工作台',
  nodes: '节点',
  providers: '模型提供商',
  skills: '技能',
  settings: '设置',
  audit: '审计日志',
  sessions: '会话列表',
}

export function sessionDotClass(status: string): string {
  if (status === SESSION_RUNNING) return 'dot-run'
  if (status === SESSION_PENDING_DECISION) return 'dot-warn'
  if (status === SESSION_FAILED) return 'dot-err'
  if (status === SESSION_DONE) return 'dot-on'
  return 'dot-off'
}

export function nodeDotClass(status: string): string {
  return status === NODE_ONLINE ? 'dot-on' : 'dot-off'
}

export function formatTimestamp(at: number): string {
  const date = new Date(at * 1000)
  const pad = (value: number): string => String(value).padStart(2, '0')
  return `${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}`
}

export function formatClock(at: number): string {
  const date = new Date(at * 1000)
  const pad = (value: number): string => String(value).padStart(2, '0')
  return `${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`
}

export const shortcutKeys = [
  { keys: '⌘K / Ctrl+K', action: '命令面板', note: '跳页面 / 找会话' },
  { keys: 'Esc', action: '关闭浮层', note: '选择菜单 / 命令面板 / 续期' },
  { keys: 'g c / g i / g e / g n / g t', action: '新对话 / 收件箱 / 环境 / 节点 / 标签', note: '输入框内不触发' },
  { keys: 'Enter', action: '发送', note: 'Shift+Enter 换行' },
] as const

export function routeForCommand(command: string): ViewName | null {
  const map: Record<string, ViewName> = {
    'g c': 'chat',
    'g i': 'inbox',
    'g e': 'environments',
    'g n': 'nodes',
    'g t': 'tags',
  }
  return map[command] ?? null
}

export function validatePassword(password: string, confirm: string): string | null {
  if (password.length < 8) return '密码至少 8 位'
  if (password !== confirm) return '两次密码不一致'
  return null
}

export function truncateTitle(text: string, max = 24): string {
  const trimmed = text.trim()
  return trimmed.length > max ? `${trimmed.slice(0, max)}…` : trimmed
}
