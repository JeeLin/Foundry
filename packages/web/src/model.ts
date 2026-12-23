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
