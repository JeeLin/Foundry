import { readFileSync } from 'node:fs'
import { mount } from '@vue/test-utils'
import { describe, expect, it } from 'vitest'
import type { Plugin } from 'vite'
import ConversationWorkspace from './components/ConversationWorkspace.vue'
import DeviceOverview from './components/DeviceOverview.vue'
import AgentTable from './components/AgentTable.vue'
import JoinDevicePage from './components/JoinDevicePage.vue'
import ProjectPage from './components/ProjectPage.vue'
import TaskBoard from './components/TaskBoard.vue'
import {
  THEMES,
  THEME_COLORS,
  THEME_STORAGE_KEY,
  applyTheme,
  initTheme,
  loadTheme,
  resolveTheme,
  saveTheme,
  themeLabel,
  nextTheme,
} from './theme'
import { buildThemeBootScript } from './theme-boot'
import { THEME_BOOT_FILE, THEME_BOOT_URL, themeBootPlugin } from '../vite.config'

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
  it('writes the data-theme attribute and a matching color-scheme', () => {
    const root = document.createElement('div')
    root.style.color = 'red'
    applyTheme('eye', root)
    expect(root.dataset.theme).toBe('eye')
    expect(root.style.colorScheme).toBe('dark')
    // Native controls/scrollbars follow color-scheme; eye is a dark variant.
    expect(root.getAttribute('style')).toContain('color: red;')
    expect(root.getAttribute('style')).toContain('color-scheme: dark')
    applyTheme('light', root)
    expect(root.dataset.theme).toBe('light')
    expect(root.style.colorScheme).toBe('light')
    expect(root.getAttribute('style')).toContain('color-scheme: light')
    applyTheme('dark', root)
    expect(root.dataset.theme).toBe('dark')
    expect(root.style.colorScheme).toBe('dark')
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

describe('nextTheme', () => {
  it('cycles dark to eye to light and back', () => {
    expect(nextTheme('dark')).toBe('eye')
    expect(nextTheme('eye')).toBe('light')
    expect(nextTheme('light')).toBe('dark')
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
  // F41/#26 + FD-18: index.html must never carry an inline boot script
  // (the Hub CSP `script-src 'self'` blocks it). The Vite plugin instead
  // emits the external classic script theme-boot.js and references it
  // blocking from <head>; buildThemeBootScript() is the exact body of
  // that file, so executing it here guards the real artifact — deleting
  // the colorScheme line in the generator turns these tests red.
  const boot = buildThemeBootScript()

  function stripScripts(value: string): string[] {
    return value.match(/<script\b[^>]*>/gi) ?? []
  }

  function pluginHook<H>(hook: H): (...args: unknown[]) => unknown {
    const resolved = typeof hook === 'function' ? hook : (hook as { handler: (...args: unknown[]) => unknown }).handler
    return resolved as (...args: unknown[]) => unknown
  }

  function runBoot(stored: string | null | (() => never)): { theme: string | undefined, colorScheme: string } {
    if (!boot) throw new Error('theme-boot.js 缺少首帧主题引导脚本')
    // Real element: the boot script writes dataset.theme AND
    // style.colorScheme; a fake root without style would make the
    // colorScheme write silently no-op and could never fail.
    const root = document.createElement('html')
    const storage = {
      getItem: typeof stored === 'function' ? stored : () => stored,
    }
    new Function('localStorage', 'document', boot)(storage, { documentElement: root })
    return { theme: root.dataset.theme, colorScheme: root.style.colorScheme }
  }

  it('emits theme-boot.js and references it external blocking from <head>', () => {
    const plugin: Plugin = themeBootPlugin()
    expect(plugin.transformIndexHtml).toBeDefined()
    if (!plugin.transformIndexHtml) return
    const tags = pluginHook(plugin.transformIndexHtml)('', {
      path: '/index.html',
      filename: 'index.html',
    })
    expect(tags).toEqual([{
      tag: 'script',
      attrs: { src: '/theme-boot.js' },
      injectTo: 'head-prepend',
    }])
    if (!Array.isArray(tags)) return
    const tag = tags[0]
    if (!tag) throw new Error('theme-boot 插件没有注入脚本标签')
    expect(tag.attrs).not.toHaveProperty('async')
    expect(tag.attrs).not.toHaveProperty('defer')
    expect(tag.attrs).not.toHaveProperty('type')
    expect(tag).not.toHaveProperty('children')

    expect(plugin.generateBundle).toBeDefined()
    if (!plugin.generateBundle) return
    const generate = pluginHook(plugin.generateBundle)
    const emitted: unknown[] = []
    const context = {
      emitFile: (asset: unknown) => {
        emitted.push(asset)
        return 'theme-boot-ref'
      },
    }
    generate.call(context as never, {} as never, {}, false)
    expect(emitted).toHaveLength(1)
    const asset = emitted[0] as { type: string, fileName: string, source: string }
    expect(asset.type).toBe('asset')
    expect(asset.fileName).toBe(THEME_BOOT_FILE)
    expect(asset.source).toContain(`localStorage.getItem('${THEME_STORAGE_KEY}')`)
    expect(asset.source).toBe(`${buildThemeBootScript()}\n`)
  })

  it('keeps index.html free of inline scripts and of the boot body', () => {
    const tags = stripScripts(html)
    // Source index.html keeps only the module entry; the boot script
    // arrives as theme-boot.js through the plugin, never inline.
    expect(tags).toHaveLength(1)
    expect(tags[0]).toContain('type="module"')
    expect(tags[0]).toContain('/src/main.ts')
    expect(html).not.toContain(buildThemeBootScript())
    expect(html).not.toContain('localStorage.getItem')
    expect(html).not.toContain('unsafe-inline')
    expect(THEME_BOOT_URL).toBe('/theme-boot.js')
  })

  it('serves theme-boot.js in dev so vite dev boots the same script', () => {
    const plugin: Plugin = themeBootPlugin()
    const registered: Array<(req: unknown, res: unknown, next: () => void) => void> = []
    const server = {
      middlewares: {
        use: (middleware: (req: unknown, res: unknown, next: () => void) => void) => {
          registered.push(middleware)
        },
      },
    }
    expect(plugin.configureServer).toBeDefined()
    if (!plugin.configureServer) return
    pluginHook(plugin.configureServer).call({} as never, server as never)
    expect(registered).toHaveLength(1)
    const middleware = registered[0]
    if (!middleware) throw new Error('dev 中间件未注册')

    let nextCalls = 0
    const headers = new Map<string, string>()
    const res = {
      setHeader: (name: string, value: string) => headers.set(name, value),
      end: () => undefined,
    }
    middleware({ url: '/other.js' }, res, () => {
      nextCalls += 1
    })
    expect(nextCalls).toBe(1)
    expect(headers.get('Content-Type')).toBeUndefined()

    let body = ''
    const bootRes = {
      setHeader: (name: string, value: string) => headers.set(name, value),
      end: (chunk: string) => {
        body = chunk
      },
    }
    let bootNextCalls = 0
    middleware({ url: THEME_BOOT_URL }, bootRes, () => {
      bootNextCalls += 1
    })
    expect(bootNextCalls).toBe(0)
    expect(headers.get('Content-Type')).toBe('text/javascript; charset=utf-8')
    expect(body).toBe(`${buildThemeBootScript()}\n`)
  })

  it('runs a whitelist-only boot script in <head> before the body', () => {
    expect(boot).toBeDefined()
    if (!boot) return
    expect(html).not.toContain('localStorage.getItem')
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

  it('keeps the theme-boot storage key identical to THEME_STORAGE_KEY', () => {
    // Falsifiable guard: TS derives the key from theme-contract.json and
    // this test regenerates the boot script from the same JSON, so a key
    // change in one place cannot silently desync the first frame.
    expect(boot).toBeDefined()
    if (!boot) return
    expect(boot).toContain(`localStorage.getItem('${THEME_STORAGE_KEY}')`)
  })

  it('applies every stored valid theme before the first frame', () => {
    for (const theme of THEMES) {
      const booted = runBoot(theme)
      expect(booted.theme).toBe(theme)
      expect(booted.colorScheme).toBe(theme === 'light' ? 'light' : 'dark')
    }
  })

  it('writes nothing for unknown or missing values so CSS defaults stay dark', () => {
    for (const stored of ['solarized', '', null] as const) {
      const booted = runBoot(stored)
      expect(booted.theme).toBeUndefined()
      expect(booted.colorScheme).toBe('dark')
    }
  })

  it('does not crash when localStorage is unreadable', () => {
    const unreadable = () => {
      throw new Error('SecurityError')
    }
    expect(() => runBoot(unreadable)).not.toThrow()
    const booted = runBoot(unreadable)
    expect(booted.theme).toBeUndefined()
    // Boot aborts on the storage throw before touching colorScheme.
    expect(booted.colorScheme).toBe('')
  })
})

describe('page theme coverage', () => {
  it.each(THEMES)('renders conversation, device, agent, join, project and task pages under %s', (theme) => {
    applyTheme(theme, document.documentElement)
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

describe('applyTheme meta tag', () => {
  it('writes theme-color content when the meta element exists', () => {
    const meta = document.createElement('meta')
    meta.setAttribute('name', 'theme-color')
    document.head.appendChild(meta)
    const root = document.createElement('div')
    document.body.appendChild(root)
    try {
      applyTheme('light', root)
      expect(meta.content).toBe(THEME_COLORS.light)
    } finally {
      meta.remove()
      root.remove()
    }
  })
})

describe('nextTheme', () => {
  it('cycles through the themes and falls back to dark for unknown values', () => {
    expect(nextTheme('dark')).toBe('eye')
    expect(nextTheme('eye')).toBe('light')
    expect(nextTheme('light')).toBe('dark')
    expect(nextTheme('bogus' as never)).toBe('dark')
  })
})
