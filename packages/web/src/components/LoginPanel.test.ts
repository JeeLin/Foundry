import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import LoginPanel from './LoginPanel.vue'
import { LOGIN_HINT, SETUP_TOKEN_FILE_HINT, SETUP_TOKEN_HINT } from '../api'

describe('LoginPanel', () => {
  it('toggles each password field independently with an accessible eye button', async () => {
    const panel = mount(LoginPanel)
    const loginInput = panel.get('#fd-password')
    const loginToggle = panel.get('.fd-password-toggle')

    expect(loginInput.attributes('type')).toBe('password')
    expect(loginToggle.attributes('aria-label')).toBe('显示密码')
    expect(loginToggle.attributes('aria-pressed')).toBe('false')

    await loginToggle.trigger('click')
    expect(loginInput.attributes('type')).toBe('text')
    expect(loginToggle.attributes('aria-label')).toBe('隐藏密码')
    expect(loginToggle.attributes('aria-pressed')).toBe('true')

    await panel.get('#fd-setup-tab').trigger('click')
    const setupInput = panel.get('#fd-setup-password')
    const setupToggle = panel.get('.fd-password-toggle')
    expect(setupInput.attributes('type')).toBe('password')
    expect(setupToggle.attributes('aria-label')).toBe('显示密码')
    expect(setupToggle.attributes('aria-pressed')).toBe('false')

    await setupToggle.trigger('click')
    expect(setupInput.attributes('type')).toBe('text')
    expect(setupToggle.attributes('aria-label')).toBe('隐藏密码')
    expect(setupToggle.attributes('aria-pressed')).toBe('true')

    // The login field keeps its own revealed state after the setup field is toggled.
    await panel.get('#fd-login-tab').trigger('click')
    expect(panel.get('#fd-password').attributes('type')).toBe('text')
    expect(panel.get('.fd-password-toggle').attributes('aria-pressed')).toBe('true')

    await panel.get('#fd-password').setValue('secret')
    await panel.get('#fd-login-form').trigger('submit')
    expect(panel.emitted('submit')).toEqual([['secret']])
  })

  it('shows the Enter-to-submit hint on both forms', async () => {
    const login = mount(LoginPanel)
    expect(login.get('#fd-login-form .fd-submit-hint').text()).toBe('按 Enter 提交')

    const setup = mount(LoginPanel, { props: { initialMode: 'setup' } })
    expect(setup.get('#fd-setup-form .fd-submit-hint').text()).toBe('按 Enter 提交')
  })

  it('renders an error alert with role and alert styling class when the error prop is set', () => {
    const panel = mount(LoginPanel, { props: { error: '密码错误' } })
    const alert = panel.get('[role="alert"]')
    expect(alert.classes()).toContain('fd-error')
    expect(alert.text()).toBe('密码错误')
    // An error replaces the normal hint instead of stacking two messages.
    expect(panel.find('.fd-hint').exists()).toBe(false)
  })

  it('derives all first-run token guidance from the shared constants, with no duplicate', () => {
    const panel = mount(LoginPanel, { props: { initialMode: 'setup' } })
    // Single source of truth: the two hint paragraphs come straight from api.ts.
    expect(panel.get('[data-testid="setup-token-file-hint"]').text()).toBe(SETUP_TOKEN_FILE_HINT)
    expect(panel.get('.fd-hint').text()).toBe(SETUP_TOKEN_HINT)
    const guidance = `${SETUP_TOKEN_HINT} ${SETUP_TOKEN_FILE_HINT}`
    expect(guidance).toContain('hub: initial setup token')
    expect(guidance).toContain('setup-token.txt')
    expect(guidance).toContain('0600')
    expect(guidance).toContain('删除')
    // No third hardcoded copy rendered next to the fields.
    expect(panel.find('.fd-setup-guide').exists()).toBe(false)
  })

  it('keeps a single compact card title without repeating the Foundry brand', () => {
    const login = mount(LoginPanel)
    const title = login.get('h2#fd-login-title')
    expect(title.text()).toBe('登录')
    expect(title.text()).not.toContain('Foundry')
    expect(login.find('.fd-card__brand .fd-brand__mark').exists()).toBe(false)
    expect(login.get('.fd-hint').text()).toBe(LOGIN_HINT)

    const setup = mount(LoginPanel, { props: { initialMode: 'setup' } })
    expect(setup.get('h2#fd-login-title').text()).toBe('首次设置')
  })

  it('clears fields when switching modes but keeps the current mode on a no-op tab click', async () => {
    const panel = mount(LoginPanel)
    await panel.get('#fd-password').setValue('pw')

    // Clicking the already-selected tab must not discard what was typed.
    await panel.get('#fd-login-tab').trigger('click')
    expect((panel.get('#fd-password').element as HTMLInputElement).value).toBe('pw')

    await panel.get('#fd-setup-tab').trigger('click')
    expect(panel.find('#fd-login-form').exists()).toBe(false)
    expect(panel.find('#fd-setup-form').exists()).toBe(true)
    await panel.get('#fd-setup-token').setValue('token')
    await panel.get('#fd-setup-password').setValue('new-password')

    await panel.get('#fd-login-tab').trigger('click')
    expect(panel.find('#fd-login-form').exists()).toBe(true)
    expect((panel.get('#fd-password').element as HTMLInputElement).value).toBe('')

    await panel.get('#fd-setup-tab').trigger('click')
    expect((panel.get('#fd-setup-token').element as HTMLInputElement).value).toBe('')
    expect((panel.get('#fd-setup-password').element as HTMLInputElement).value).toBe('')
  })

  it('emits setup credentials from the first-run form', async () => {
    const panel = mount(LoginPanel, { props: { initialMode: 'setup' } })
    await panel.get('#fd-setup-token').setValue('tok')
    await panel.get('#fd-setup-password').setValue('new-pw')
    await panel.get('#fd-setup-form').trigger('submit')
    expect(panel.emitted('setup')).toEqual([['tok', 'new-pw']])
  })

  it('follows initialMode changes after mount', async () => {
    const panel = mount(LoginPanel)
    expect(panel.find('#fd-login-form').exists()).toBe(true)

    await panel.setProps({ initialMode: 'setup' })
    expect(panel.find('#fd-setup-form').exists()).toBe(true)
    expect(panel.get('h2#fd-login-title').text()).toBe('首次设置')

    await panel.setProps({ initialMode: 'login' })
    expect(panel.find('#fd-login-form').exists()).toBe(true)
    expect(panel.get('h2#fd-login-title').text()).toBe('登录')
  })
})
