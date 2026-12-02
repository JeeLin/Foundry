import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import PageShell from './PageShell.vue'
import type { Theme } from '../theme'

function mountShell(overrides: { active?: 'device' | 'conversation', theme?: Theme } = {}): ReturnType<typeof mount> {
  return mount(PageShell, {
    props: {
      active: overrides.active ?? 'device',
      authenticated: true,
      theme: overrides.theme ?? 'dark',
    },
    slots: { default: '<p data-testid="slot-body">页面内容</p>' },
  })
}

describe('PageShell', () => {
  it('renders the four scenes in a scenes group above a device group', () => {
    const shell = mountShell()
    const sceneGroup = shell.get('[data-group="scenes"]')
    const deviceGroup = shell.get('[data-group="devices"]')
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
})
