import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import PageShell from './PageShell.vue'
import { PAGE_KEYS, STAGE_LABEL } from '../page-key'
import type { Theme } from '../theme'

function mountShell(
  overrides: {
    active?: 'device' | 'conversation'
    theme?: Theme
    collapsed?: boolean
    conversations?: Array<{ session_id: string, label: string }>
  } = {},
): ReturnType<typeof mount> {
  return mount(PageShell, {
    props: {
      active: overrides.active ?? 'device',
      authenticated: true,
      theme: overrides.theme ?? 'dark',
      collapsed: overrides.collapsed ?? false,
      conversations: overrides.conversations ?? [],
    },
    slots: { default: '<p data-testid="slot-body">页面内容</p>' },
  })
}

describe('PageShell', () => {
  it('renders the stage-1 destinations, scenes and management in three groups', () => {
    const shell = mountShell()
    const projectGroup = shell.get('[data-group="projects"]')
    const sceneGroup = shell.get('[data-group="scenes"]')
    const deviceGroup = shell.get('[data-group="devices"]')
    expect(
      projectGroup.findAll('.fd-navitem').map((item) => item.attributes('id')),
    ).toEqual(['fd-nav-project', 'fd-nav-task'])
    expect(
      sceneGroup.findAll('.fd-navitem').map((item) => item.attributes('id')),
    ).toEqual(['fd-nav-conversation', 'fd-nav-agent'])
    expect(
      deviceGroup.findAll('.fd-navitem').map((item) => item.attributes('id')),
    ).toEqual(['fd-nav-device', 'fd-nav-join'])
    // 设备组钉在底部：唯一手段是 margin-top:auto，因此 CSS 类必须存在。
    expect(deviceGroup.classes()).toContain('fd-sidenav__group--bottom')
    expect(sceneGroup.classes()).not.toContain('fd-sidenav__group--bottom')
    // 每个场景项都要有可见文案，否则侧栏只剩 id。
    for (const item of shell.findAll('.fd-navitem')) {
      expect(item.text().length).toBeGreaterThan(0)
    }
  })

  it('keeps title and label semantics aligned for both nav groups', () => {
    const shell = mountShell()
    for (const item of shell.findAll('.fd-navitem')) {
      const id = item.attributes('id') ?? ''
      const key = id.replace('fd-nav-', '')
      expect(item.attributes('title')).toBe(item.get('.fd-navitem__label').text())
      expect(item.find('.fd-navitem__icon').exists()).toBe(true)
      expect(key.length).toBeGreaterThan(0)
    }
  })

  it('renders one nav item for every PAGE_KEYS entry (runtime side of the exhaustive map)', () => {
    const shell = mountShell()
    // The type-level `Record<PageKey, NavConfig>` makes a missing entry a
    // type-check error; this runtime check catches a config that compiles but
    // renders under the wrong id/group. Adding a key must fail type-check first,
    // then this test must be updated with the new nav entry.
    expect(shell.findAll('.fd-navitem')).toHaveLength(PAGE_KEYS.length)
    for (const key of PAGE_KEYS) {
      expect(shell.find(`#fd-nav-${key}`).exists()).toBe(true)
    }
  })

  it('marks exactly the active scene as the current page', () => {
    const shell = mountShell({ active: 'conversation' })
    const current = shell.findAll('.fd-navitem').filter((item) => item.attributes('aria-current') === 'page')
    expect(current).toHaveLength(1)
    expect(current[0]?.attributes('id')).toBe('fd-nav-conversation')
    expect(shell.get('#fd-nav-device').attributes('aria-current')).toBeUndefined()
  })

  it('emits navigate with the scene key when a nav item is clicked', async () => {
    const shell = mountShell()
    await shell.get('#fd-nav-join').trigger('click')
    await shell.get('#fd-nav-agent').trigger('click')
    expect(shell.emitted('navigate')).toEqual([['join'], ['agent']])
  })

  it('reflects the current theme with aria-pressed and emits the picked one', async () => {
    const shell = mountShell({ theme: 'eye' })
    expect(shell.get('#fd-theme-dark').attributes('aria-pressed')).toBe('false')
    expect(shell.get('#fd-theme-light').attributes('aria-pressed')).toBe('false')
    expect(shell.get('#fd-theme-eye').attributes('aria-pressed')).toBe('true')
    expect(shell.findAll('.fd-themes__option').map((option) => option.text())).toEqual([
      '黑暗',
      '明亮',
      '护眼',
    ])

    await shell.get('#fd-theme-light').trigger('click')
    expect(shell.emitted('set-theme')).toEqual([['light']])
  })

  it('hides the global actions before authentication and renders the slot when authenticated', () => {
    const anonymous = mount(PageShell, {
      props: { active: 'device', authenticated: false, theme: 'dark' },
      slots: { default: '<p data-testid="slot-body">页面内容</p>' },
    })
    expect(anonymous.find('#fd-refresh').exists()).toBe(false)
    expect(anonymous.get('[data-testid="slot-body"]').text()).toBe('页面内容')

    const authenticated = mountShell()
    expect(authenticated.find('#fd-refresh').exists()).toBe(true)
    expect(authenticated.get('[data-testid="slot-body"]').text()).toBe('页面内容')
  })

  it('puts a project group above the scenes and pins the device group last', async () => {
    const shell = mountShell()
    const groups = shell.findAll('.fd-sidenav__group').map((group) => group.attributes('data-group'))
    expect(groups).toEqual(['projects', 'scenes', 'devices'])
    expect(shell.get('.fd-stage').text()).toBe(STAGE_LABEL)
    expect(shell.find('[data-state="projects-unavailable"]').exists()).toBe(false)

    await shell.get('#fd-sidebar-toggle').trigger('click')
    expect(shell.emitted('toggle-sidebar')).toHaveLength(1)
  })

  it('renders the conversation list only when the Hub reported sessions', () => {
    expect(mountShell().get('[data-state="conversations-empty"]').text()).toBe('还没有会话')

    const shell = mountShell({
      conversations: [{ session_id: 'sess-1', label: 'dsh @ mac-mini' }],
    })
    expect(shell.find('[data-state="conversations-empty"]').exists()).toBe(false)
    const rows = shell.findAll('[data-session-id]')
    expect(rows).toHaveLength(1)
    expect(rows[0]?.attributes('data-session-id')).toBe('sess-1')
    expect(rows[0]?.text()).toBe('dsh @ mac-mini')
  })

  it('exposes the collapse state on the toggle and the frame', async () => {
    const expanded = mountShell({ collapsed: false })
    expect(expanded.get('#fd-sidebar-toggle').attributes('aria-expanded')).toBe('true')
    expect(expanded.get('#fd-sidebar-toggle').attributes('aria-label')).toBe('收起侧栏')
    expect(expanded.get('.fd-workspace').attributes('data-collapsed')).toBe('false')

    const collapsed = mountShell({ collapsed: true })
    expect(collapsed.get('#fd-sidebar-toggle').attributes('aria-expanded')).toBe('false')
    expect(collapsed.get('#fd-sidebar-toggle').attributes('aria-label')).toBe('展开侧栏')
    expect(collapsed.get('.fd-workspace').attributes('data-collapsed')).toBe('true')
    // 折叠后导航仍然可用，只是标签交给 CSS 隐藏。
    await collapsed.get('#fd-nav-device').trigger('click')
    expect(collapsed.emitted('navigate')).toEqual([['device']])
  })
})
