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

export const railOrder: ViewName[] = ['environments', 'projects', 'sessions']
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
export const pageTitles: Record<ViewName, string> = {
  workspace: '工作区',
  projects: '项目',
  environments: '环境',
  sessions: '会话列表',
  task: '任务详情',
  notifications: '通知',
  audit: '审计日志',
  settings: '设置',
  registry: 'Agent 注册表',
}
export const guideOrder = ['创建环境', '创建项目', '接入节点', '进入工作区'] as const
export const shortcutKeys = [
  '⌘K / Ctrl+K  命令面板',
  '?  快捷键列表',
  'Esc  关闭浮层',
  'g w / g s  工作区',
  'g p  项目',
  'g e  环境',
  'g n  通知',
  'n p / n e / n r  新建项目 / 环境 / 资源',
  'r ssh / r sql  打开资源',
] as const

export function isSupportedView(value: string): value is ViewName {
  return Object.prototype.hasOwnProperty.call(pageRoutes, value)
}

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
