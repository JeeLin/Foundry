import { readFileSync } from 'node:fs'
import { mount } from '@vue/test-utils'
import { describe, expect, it } from 'vitest'
import ConversationWorkspace from './components/ConversationWorkspace.vue'
import DeviceOverview from './components/DeviceOverview.vue'
import AgentTable from './components/AgentTable.vue'
import JoinDevicePage from './components/JoinDevicePage.vue'
import ProjectPage from './components/ProjectPage.vue'
import TaskBoard from './components/TaskBoard.vue'
import {
  THEMES,
  THEME_STORAGE_KEY,
  applyTheme,
  initTheme,
  loadTheme,
  resolveTheme,
  saveTheme,
  themeLabel,
} from './theme'

describe('resolveTheme', () => {
  it('returns the stored theme for every valid value', () => {
    for (const theme of THEMES) {
      expect(resolveTheme(theme)).toBe(theme)
    }
  })

  it('defaults to dark when nothing is stored', () => {
    // 深色优先是产品基调：系统是浅色也不改变首屏主题。
    expect(resolveTheme(null)).toBe('dark')
  })

  it('falls back to dark for unknown stored values', () => {
    expect(resolveTheme('solarized')).toBe('dark')
    expect(resolveTheme('')).toBe('dark')
  })
})

describe('applyTheme', () => {
  it('writes only the data-theme attribute', () => {
    const root = document.createElement('div')
    root.style.color = 'red'
    applyTheme('eye', root)
    expect(root.dataset.theme).toBe('eye')
    expect(root.getAttribute('style')).toBe('color: red;')
    applyTheme('light', root)
    expect(root.dataset.theme).toBe('light')
  })
})

describe('saveTheme and loadTheme', () => {
  it('round-trips through storage under the documented key', () => {
    const store = new Map<string, string>()
    const storage = {
      getItem: (key: string) => store.get(key) ?? null,
      setItem: (key: string, value: string) => void store.set(key, value),
    }
    expect(saveTheme('eye', storage)).toBe(true)
    expect(store.get(THEME_STORAGE_KEY)).toBe('eye')
    expect(loadTheme(storage)).toBe('eye')
  })

  it('reports failure instead of throwing when writes are rejected', () => {
    const storage = {
      setItem: () => {
        throw new Error('QuotaExceededError')
      },
    }
    expect(saveTheme('dark', storage)).toBe(false)
  })

  it('treats unreadable storage as no stored choice', () => {
    const storage = {
      getItem: () => {
        throw new Error('SecurityError')
      },
    }
    expect(loadTheme(storage)).toBeNull()
  })
})

describe('themeLabel', () => {
  it('labels every theme', () => {
    expect(THEMES.map(themeLabel)).toEqual(['黑暗', '明亮', '护眼'])
  })
})

describe('initTheme', () => {
  it('applies the stored choice and returns it', () => {
    const root = document.createElement('div')
    const storage = { getItem: () => 'eye', setItem: () => undefined, removeItem: () => undefined, clear: () => undefined, key: () => null, length: 0 } as unknown as Storage
    expect(initTheme(root, storage)).toBe('eye')
    expect(root.dataset.theme).toBe('eye')
  })

  it('falls back to dark when nothing is stored', () => {
    const root = document.createElement('div')
    const storage = { getItem: () => null, setItem: () => undefined, removeItem: () => undefined, clear: () => undefined, key: () => null, length: 0 } as unknown as Storage
    expect(initTheme(root, storage)).toBe('dark')
    expect(root.dataset.theme).toBe('dark')
  })
})

describe('index.html boot theme', () => {
  const html = readFileSync('index.html', 'utf8')
  const head = html.slice(html.indexOf('<head>'), html.indexOf('</head>'))
  const boot = [...head.matchAll(/<script>([\s\S]*?)<\/script>/g)]
    .map((match) => match[1] ?? '')
    .find((script) => script.includes('fd-theme'))

  function runBoot(stored: string | null | (() => never)): string | undefined {
    if (!boot) throw new Error('index.html 缺少首帧主题内联脚本')
    const root = { dataset: {} as Record<string, string> }
    const storage = {
      getItem: typeof stored === 'function' ? stored : () => stored,
    }
    new Function('localStorage', 'document', boot)(storage, { documentElement: root })
    return root.dataset.theme
  }

  it('runs a whitelist-only boot script in <head> before the body', () => {
    expect(boot).toBeDefined()
    if (!boot) return
    expect(html.indexOf(boot)).toBeLessThan(html.indexOf('<body>'))
    expect(boot).toContain('document.documentElement.dataset.theme = fdTheme')
    // The write is guarded by explicit whitelist comparisons, never the raw string.
    const guard = boot.indexOf('fdTheme === \'dark\'')
    const write = boot.indexOf('document.documentElement.dataset.theme')
    expect(guard).toBeGreaterThan(-1)
    expect(guard).toBeLessThan(write)
    for (const theme of THEMES) {
      expect(boot).toContain(`fdTheme === '${theme}'`)
    }
  })

  it('keeps the inline boot storage key identical to THEME_STORAGE_KEY', () => {
    // Falsifiable guard: changing the TS constant without updating index.html
    // makes this red, so the first frame can never read a different key.
    expect(boot).toBeDefined()
    if (!boot) return
    expect(boot).toContain(`localStorage.getItem('${THEME_STORAGE_KEY}')`)
  })

  it('applies every stored valid theme before the first frame', () => {
    for (const theme of THEMES) {
      expect(runBoot(theme)).toBe(theme)
    }
  })

  it('writes nothing for unknown or missing values so CSS defaults stay dark', () => {
    expect(runBoot('solarized')).toBeUndefined()
    expect(runBoot('')).toBeUndefined()
    expect(runBoot(null)).toBeUndefined()
  })

  it('does not crash when localStorage is unreadable', () => {
    const unreadable = () => {
      throw new Error('SecurityError')
    }
    expect(() => runBoot(unreadable)).not.toThrow()
    expect(runBoot(unreadable)).toBeUndefined()
  })
})

describe('page theme coverage', () => {
  it.each(THEMES)('renders conversation, device, agent, join, project and task pages under %s', (theme) => {
    document.documentElement.dataset.theme = theme
    const deviceView = {
      node_id: 'node-a',
      fingerprint: 'aa:bb',
      display_name: '工作台',
      status: 'online' as const,
      last_heartbeat: '刚刚',
      created_at: '2026-12-01',
    }
    const pages = [
      mount(ConversationWorkspace, { props: { events: [], loading: false } }),
      mount(DeviceOverview, { props: { devices: [deviceView], loading: false } }),
      mount(AgentTable, { props: { agents: [], loading: false, nodeId: 'node-a' } }),
      mount(JoinDevicePage, { props: { tokens: [], loading: false, hubUrl: 'ws://127.0.0.1:8080' } }),
      mount(ProjectPage),
      mount(TaskBoard),
    ]
    try {
      expect(document.documentElement.dataset.theme).toBe(theme)
      for (const page of pages) {
        expect(page.element.textContent?.length ?? 0).toBeGreaterThan(0)
      }
    } finally {
      for (const page of pages) {
        page.unmount()
      }
    }
  })
})
