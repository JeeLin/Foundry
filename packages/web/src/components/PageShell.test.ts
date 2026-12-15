import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import PageShell from './PageShell.vue'
import { PAGE_KEYS, type PageKey } from '../page-key'
import { nextTheme, type Theme } from '../theme'

function mountShell(overrides: { active?: PageKey, theme?: Theme, refreshDisabled?: boolean, refreshBusy?: boolean } = {}): ReturnType<typeof mount> {
  return mount(PageShell, {
    props: {
      active: overrides.active ?? 'project',
      authenticated: true,
      theme: overrides.theme ?? 'dark',
      refreshDisabled: overrides.refreshDisabled,
      refreshBusy: overrides.refreshBusy,
    },
    slots: { default: '<p data-testid="slot-body">页面内容</p>' },
  })
}

describe('PageShell', () => {
  it('renders exactly the three product destinations in nav order with key hints', () => {
    const shell = mountShell()
    expect(
      shell.findAll('.fd-siderail__nav-link').map((item) => item.attributes('id')),
    ).toEqual(PAGE_KEYS.map((key) => `fd-nav-${key}`))
    expect(shell.findAll('.fd-siderail__nav-link').map((item) => item.text())).toEqual([
      '首页g h',
      '项目g p',
      '设置g s',
    ])
  })

  it('marks exactly the active page as current', () => {
    const current = mountShell().findAll('.fd-siderail__nav-link').filter(
      (item) => item.attributes('aria-current') === 'page',
    )
    expect(current).toHaveLength(1)
    expect(current[0]?.attributes('id')).toBe('fd-nav-project')

    const project = mountShell({ active: 'project' })
    const projectCurrent = project.findAll('.fd-siderail__nav-link').filter(
      (item) => item.attributes('aria-current') === 'page',
    )
    expect(projectCurrent).toHaveLength(1)
    expect(projectCurrent[0]?.attributes('id')).toBe('fd-nav-project')
  })

  it('renders the rail jump as a button, not a search input, and emits focus-search on click', async () => {
    const shell = mountShell()
    const jump = shell.get('#fd-rail-search')
    expect(jump.element.tagName).toBe('BUTTON')
    expect(jump.attributes('type')).toBe('button')
    expect(jump.attributes('aria-label')).toContain('⌘K')
    expect(jump.text()).toContain('跳到派活框')
    expect(jump.text()).toContain('⌘K')
    expect(shell.find('input').exists()).toBe(false)
    // A native button fires on Enter/Space keydown by browser default;
    // the shell must not swallow keystrokes or carry a typed value.
    await jump.trigger('keydown', { key: 'a' })
    expect(shell.emitted('focus-search')).toBeUndefined()
    await jump.trigger('click')
    expect(shell.emitted('focus-search')).toHaveLength(1)
  })

  it('emits open-help from the shortcuts entry', async () => {
    const shell = mountShell()
    expect(shell.get('#fd-open-help').text()).toContain('快捷键')
    await shell.get('#fd-open-help').trigger('click')
    expect(shell.emitted('open-help')).toHaveLength(1)
  })

  it('emits navigate with the page key when a nav link is clicked', async () => {
    const shell = mountShell()
    await shell.get('#fd-nav-settings').trigger('click')
    await shell.get('#fd-nav-project').trigger('click')
    expect(shell.emitted('navigate')).toEqual([['settings'], ['project']])
  })

  it('keeps the direct-chat action in the siderail', async () => {
    const shell = mountShell()
    expect(shell.get('#fd-nav-conversation').text()).toBe('直接对话')
    await shell.get('#fd-nav-conversation').trigger('click')
    expect(shell.emitted('open-new-session')).toHaveLength(1)
  })

  it('cycles the theme from the siderail footer button', async () => {
    const shell = mountShell()
    await shell.get('#fd-theme-toggle').trigger('click')
    expect(shell.emitted('set-theme')).toEqual([['eye']])
    await shell.get('[data-testid="theme-toggle"]').trigger('click')
    expect(shell.emitted('set-theme')).toEqual([['eye'], ['eye']])
    expect(shell.get('#fd-theme-toggle').text()).toContain('切换主题')
    // The theme row uses the same NavIcon glyph box as the other rail rows.
    expect(shell.get('#fd-theme-toggle').find('svg').exists()).toBe(true)
    expect(shell.get('#fd-theme-toggle').text()).not.toContain('◐')
    expect(nextTheme('eye')).toBe('light')
    expect(nextTheme('light')).toBe('dark')
    expect(nextTheme('dark')).toBe('eye')
  })

  it('keeps refresh, password and logout controls in a siderail menu', async () => {
    const shell = mountShell()
    const menu = shell.get('[data-testid="siderail-menu"]')
    expect(menu.findAll('button').map((item) => item.attributes('id'))).toEqual([
      'fd-refresh',
      'fd-change-password',
      'fd-logout',
    ])
    await shell.get('#fd-refresh').trigger('click')
    await shell.get('#fd-change-password').trigger('click')
    await shell.get('#fd-logout').trigger('click')
    expect(shell.emitted('refresh')).toHaveLength(1)
    expect(shell.emitted('change-password')).toHaveLength(1)
    expect(shell.emitted('logout')).toHaveLength(1)

    expect(shell.findAll('.fd-siderail__menu-list button').map((item) => item.text())).toEqual([
      '刷新数据',
      '修改密码',
      '退出登录',
    ])
  })

  it('disables refresh when refreshDisabled and labels a busy refresh', async () => {
    const disabled = mountShell({ refreshDisabled: true })
    const refresh = disabled.get('#fd-refresh')
    expect((refresh.element as HTMLButtonElement).disabled).toBe(true)
    expect(refresh.attributes('aria-busy')).toBeUndefined()
    expect(refresh.text()).toBe('刷新数据')
    await refresh.trigger('click')
    expect(disabled.emitted('refresh')).toBeUndefined()

    const busy = mountShell({ refreshBusy: true })
    const busyRefresh = busy.get('#fd-refresh')
    expect(busyRefresh.attributes('aria-busy')).toBe('true')
    expect(busyRefresh.text()).toBe('刷新中…')
    expect(busyRefresh.attributes('disabled')).toBeUndefined()
  })

  it('renders the siderail shell without session lists or display panels', () => {
    const shell = mountShell()
    expect(shell.find('.fd-sidebar').exists()).toBe(false)
    expect(shell.find('.fd-sidenav').exists()).toBe(false)
    expect(shell.find('.fd-topbar').exists()).toBe(false)
    expect(shell.find('[data-session-id]').exists()).toBe(false)
    expect(shell.find('[data-state="conversations-empty"]').exists()).toBe(false)
    expect(shell.find('.fd-themes').exists()).toBe(false)
    expect(shell.find('.fd-siderail').attributes('data-testid')).toBe('siderail')
  })

  it('hides account controls before authentication but still renders the slot', () => {
    const anonymous = mount(PageShell, {
      props: { active: 'project', authenticated: false, theme: 'dark' },
      slots: { default: '<p data-testid="slot-body">页面内容</p>' },
    })
    expect(anonymous.find('#fd-refresh').exists()).toBe(false)
    expect(anonymous.find('[data-testid="siderail-menu"]').exists()).toBe(false)
    expect(anonymous.get('[data-testid="slot-body"]').text()).toBe('页面内容')
    expect(mountShell().get('[data-testid="slot-body"]').text()).toBe('页面内容')
  })
})
