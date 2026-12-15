import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import LoginPanel from './LoginPanel.vue'

// Hand-written literals for the api.ts hint copy. They intentionally do NOT
// import the production constants: if the copy changes, these assertions
// must fail — that is the point of pinning rendered text.
const LOGIN_HINT_TEXT = '该 Hub 已设置密码，请用密码登录'
const SETUP_TOKEN_HINT_TEXT = '首次使用请输入 Hub 启动时打印的 setup token（Hub 控制台 stderr 的 “hub: initial setup token” 一行；该 token 只在首次创建时生成，重启不会更换）'
const SETUP_TOKEN_FILE_HINT_TEXT = '首设令牌写在服务端数据目录的 setup-token.txt（权限 0600）；设置密码成功后该文件立即删除。'

describe('LoginPanel', () => {
  it('toggles the login password field with an accessible eye button', async () => {
    const panel = mount(LoginPanel)
    const loginInput = panel.get('#fd-password')
    const loginToggle = panel.get('#fd-login-form .fd-password-toggle')

    expect(loginInput.attributes('type')).toBe('password')
    expect(loginToggle.attributes('aria-label')).toBe('显示密码')
    expect(loginToggle.attributes('aria-pressed')).toBe('false')

    await loginToggle.trigger('click')
    expect(loginInput.attributes('type')).toBe('text')
    expect(loginToggle.attributes('aria-label')).toBe('隐藏密码')
    expect(loginToggle.attributes('aria-pressed')).toBe('true')
  })

  it('toggles the setup password field independently in setup mode', async () => {
    const panel = mount(LoginPanel, { props: { initialMode: 'setup' } })
    const setupInput = panel.get('#fd-setup-password')
    const setupToggle = panel.get('#fd-setup-form .fd-password-toggle')
    expect(setupInput.attributes('type')).toBe('password')
    expect(setupToggle.attributes('aria-label')).toBe('显示密码')
    expect(setupToggle.attributes('aria-pressed')).toBe('false')

    await setupToggle.trigger('click')
    expect(setupInput.attributes('type')).toBe('text')
    expect(setupToggle.attributes('aria-label')).toBe('隐藏密码')
    expect(setupToggle.attributes('aria-pressed')).toBe('true')
  })

  it('renders no tabs or submit hints', () => {
    const panel = mount(LoginPanel)
    expect(panel.find('.fd-submit-hint').exists()).toBe(false)
    expect(panel.find('[role="tablist"]').exists()).toBe(false)
  })

  it('renders one compact error alert inside the login card when the error prop is set', () => {
    const panel = mount(LoginPanel, { props: { error: '密码错误' } })
    const card = panel.get('[data-card="login"]')
    const alert = card.get('[data-auth-error][data-testid="login-error"]')
    expect(alert.classes()).toContain('fd-error')
    expect(alert.attributes('role')).toBe('alert')
    expect(alert.text()).toBe('密码错误')
    expect(panel.findAll('[data-testid="login-error"]')).toHaveLength(1)
    expect(card.element.contains(alert.element)).toBe(true)
    // The subtitle stays put: showing the error must not change the line
    // count above the form.
    expect(card.get('.fd-hint').text()).toBe(LOGIN_HINT_TEXT)
    // The error slot sits inside the card, above the form it belongs to.
    const slot = card.get('[data-auth-error-slot]')
    const form = card.get('#fd-login-form')
    expect(slot.element.compareDocumentPosition(form.element) & Node.DOCUMENT_POSITION_FOLLOWING).not.toBe(0)
    expect(alert.element.compareDocumentPosition(form.element) & Node.DOCUMENT_POSITION_FOLLOWING).not.toBe(0)
  })

  it('renders no error alert when no error is supplied', () => {
    const panel = mount(LoginPanel)
    expect(panel.find('[data-auth-error]').exists()).toBe(false)
    expect(panel.find('[data-testid="login-error"]').exists()).toBe(false)
    expect(panel.get('.fd-hint').text()).toBe(LOGIN_HINT_TEXT)
    // The slot is always rendered (empty here) so the card position and the
    // fields below it do not move when an error later appears.
    const slot = panel.get('[data-auth-error-slot]')
    expect(slot.text()).toBe('')
    expect(slot.find('[data-auth-error]').exists()).toBe(false)
  })

  it('keeps exactly one explanatory line on the login page', () => {
    const panel = mount(LoginPanel)
    expect(panel.findAll('.fd-hint')).toHaveLength(1)
    expect(panel.get('.fd-hint').text()).toBe(LOGIN_HINT_TEXT)
    expect(panel.text()).not.toContain('输入密码进入 Foundry')
    expect(panel.text()).not.toContain('密码在首次设置时写入')
    expect(panel.text()).not.toContain('个人自托管项目平台：设备接入后')
    expect(panel.find('.fd-auth-footnote').exists()).toBe(false)
    expect(panel.find('.fd-auth-card__footnote').exists()).toBe(false)
  })

  it('disables the login submit button while submitting and re-enables it when the error arrives', async () => {
    const panel = mount(LoginPanel)
    await panel.get('#fd-password').setValue('secret')
    await panel.get('#fd-login-form').trigger('submit')
    expect(panel.emitted('submit')).toEqual([['secret']])

    const busyButton = panel.get('[data-testid="login-submit"]')
    expect((busyButton.element as HTMLButtonElement).disabled).toBe(true)
    expect(busyButton.attributes('aria-busy')).toBe('true')
    expect(busyButton.text()).toBe('登录中…')

    // A second submit while busy is ignored instead of double-emitting.
    await panel.get('#fd-login-form').trigger('submit')
    expect(panel.emitted('submit')).toEqual([['secret']])
    expect((panel.get('[data-testid="login-submit"]').element as HTMLButtonElement).disabled).toBe(true)

    // The failure lands in the card slot and the form becomes retryable.
    await panel.setProps({ error: '密码错误' })
    const retryButton = panel.get('[data-testid="login-submit"]')
    expect((retryButton.element as HTMLButtonElement).disabled).toBe(false)
    expect(retryButton.attributes('aria-busy')).toBeUndefined()
    expect(retryButton.text()).toBe('登录')
    expect(panel.get('[data-card="login"] [data-testid="login-error"]').text()).toBe('密码错误')
  })

  it('disables the setup submit button while submitting', async () => {
    const panel = mount(LoginPanel, { props: { initialMode: 'setup' } })
    await panel.get('#fd-setup-token').setValue('tok')
    await panel.get('#fd-setup-password').setValue('new-pw')
    await panel.get('#fd-setup-form').trigger('submit')
    expect(panel.emitted('setup')).toEqual([['tok', 'new-pw']])
    const busyButton = panel.get('[data-testid="setup-submit"]')
    expect((busyButton.element as HTMLButtonElement).disabled).toBe(true)
    expect(busyButton.text()).toBe('提交中…')
    await panel.get('#fd-setup-form').trigger('submit')
    expect(panel.emitted('setup')).toEqual([['tok', 'new-pw']])
    await panel.setProps({ error: '密码错误' })
    expect((panel.get('[data-testid="setup-submit"]').element as HTMLButtonElement).disabled).toBe(false)
    expect(panel.get('[data-card="setup"]').element.contains(panel.get('[data-testid="login-error"]').element)).toBe(true)
  })

  it('keeps the empty error slot in place when the error clears', async () => {
    const panel = mount(LoginPanel, { props: { error: '密码错误' } })
    expect(panel.get('[data-testid="login-error"]').text()).toBe('密码错误')
    await panel.setProps({ error: undefined })
    expect(panel.find('[data-testid="login-error"]').exists()).toBe(false)
    expect(panel.find('[data-auth-error-slot]').exists()).toBe(true)
    expect(panel.get('.fd-hint').text()).toBe(LOGIN_HINT_TEXT)
  })

  it('derives first-run token guidance from the shared constants in setup mode', () => {
    const panel = mount(LoginPanel, { props: { initialMode: 'setup' } })
    expect(panel.get('[data-testid="setup-token-file-hint"]').text()).toBe(SETUP_TOKEN_FILE_HINT_TEXT)
    expect(panel.get('[data-card="setup"] .fd-hint').text()).toBe(SETUP_TOKEN_HINT_TEXT)
    const guidance = `${SETUP_TOKEN_HINT_TEXT} ${SETUP_TOKEN_FILE_HINT_TEXT}`
    expect(guidance).toContain('hub: initial setup token')
    expect(guidance).toContain('setup-token.txt')
    expect(guidance).toContain('0600')
    expect(guidance).toContain('删除')
    expect(panel.find('.fd-setup-guide').exists()).toBe(false)
  })

  it('uses a single titled card per mode instead of repeating the Foundry brand', () => {
    const loginPanel = mount(LoginPanel)
    expect(loginPanel.get('h2#fd-login-title').text()).toBe('登录')
    expect(loginPanel.get('h2#fd-login-title').text()).not.toContain('Foundry')
    expect(loginPanel.get('[data-card="login"] .fd-hint').text()).toBe(LOGIN_HINT_TEXT)
    expect(loginPanel.find('.fd-card__brand .fd-brand__mark').exists()).toBe(false)

    const setupPanel = mount(LoginPanel, { props: { initialMode: 'setup' } })
    expect(setupPanel.get('h2#fd-setup-title').text()).toBe('首次设置')
    expect(setupPanel.find('.fd-card__brand .fd-brand__mark').exists()).toBe(false)
  })

  it('renders only the login card and form in login mode', () => {
    const panel = mount(LoginPanel)
    expect(panel.get('[data-auth-grid]').attributes('data-active-mode')).toBe('login')
    expect(panel.get('[data-card="login"]').attributes('data-active')).toBe('true')
    expect(panel.find('#fd-login-form').exists()).toBe(true)
    expect(panel.find('#fd-setup-form').exists()).toBe(false)
    expect(panel.find('[data-card="setup"]').exists()).toBe(false)
    expect(panel.find('[data-testid="setup-token-file-hint"]').exists()).toBe(false)
  })

  it('renders only the setup card and form in setup mode', () => {
    const panel = mount(LoginPanel, { props: { initialMode: 'setup' } })
    expect(panel.get('[data-auth-grid]').attributes('data-active-mode')).toBe('setup')
    expect(panel.get('[data-card="setup"]').attributes('data-active')).toBe('true')
    expect(panel.find('#fd-setup-form').exists()).toBe(true)
    expect(panel.find('#fd-login-form').exists()).toBe(false)
    expect(panel.find('[data-card="login"]').exists()).toBe(false)
    expect(panel.find('[data-testid="setup-token-file-hint"]').text()).toBe(SETUP_TOKEN_FILE_HINT_TEXT)
  })

  it('emits login credentials from the login form', async () => {
    const panel = mount(LoginPanel)
    await panel.get('#fd-password').setValue('secret')
    await panel.get('#fd-login-form').trigger('submit')
    expect(panel.emitted('submit')).toEqual([['secret']])
    expect(panel.emitted('setup')).toBeUndefined()
  })

  it('emits setup credentials from the setup form', async () => {
    const panel = mount(LoginPanel, { props: { initialMode: 'setup' } })
    await panel.get('#fd-setup-token').setValue('tok')
    await panel.get('#fd-setup-password').setValue('new-pw')
    await panel.get('#fd-setup-form').trigger('submit')
    expect(panel.emitted('setup')).toEqual([['tok', 'new-pw']])
    expect(panel.emitted('submit')).toBeUndefined()
  })
})

describe('LoginPanel (moved from App.test)', () => {
  it('emits the submitted password and defaults to login mode', async () => {
    const wrapper = mount(LoginPanel)
    expect(wrapper.get('h2').text()).toBe('登录')
    expect(wrapper.find('#fd-login-form').exists()).toBe(true)
    expect(wrapper.find('#fd-setup-form').exists()).toBe(false)
    // Login mode explains that the hub already has a password.
    expect(wrapper.get('.fd-hint').text()).toBe(LOGIN_HINT_TEXT)
    expect(wrapper.find('[data-testid="setup-token-file-hint"]').exists()).toBe(false)
    const input = wrapper.get('#fd-password')
    ;(input.element as HTMLInputElement).value = 'typed-secret'
    await input.trigger('input')
    await wrapper.get('form').trigger('submit')
    expect(wrapper.emitted('submit')).toEqual([['typed-secret']])
  })

  it('opens in setup mode with the first-run hint when requested', () => {
    const wrapper = mount(LoginPanel, { props: { initialMode: 'setup' } })
    expect(wrapper.get('h2').text()).toBe('首次设置')
    expect(wrapper.find('#fd-setup-form').exists()).toBe(true)
    expect(wrapper.find('#fd-login-form').exists()).toBe(false)
    expect(wrapper.findAll('.fd-hint').map((hint) => hint.text())).toEqual([
      SETUP_TOKEN_HINT_TEXT,
      SETUP_TOKEN_FILE_HINT_TEXT,
    ])
    expect(wrapper.get('[data-testid="setup-token-file-hint"]').text()).toBe(SETUP_TOKEN_FILE_HINT_TEXT)
  })

  it('emits setup credentials in setup mode', async () => {
    const wrapper = mount(LoginPanel, { props: { initialMode: 'setup' } })
    expect(wrapper.get('h2').text()).toBe('首次设置')
    expect(wrapper.find('#fd-setup-form').exists()).toBe(true)
    expect(wrapper.find('#fd-login-form').exists()).toBe(false)
    const token = wrapper.get('#fd-setup-token')
    ;(token.element as HTMLInputElement).value = 'printed-token'
    await token.trigger('input')
    const password = wrapper.get('#fd-setup-password')
    ;(password.element as HTMLInputElement).value = 'new-secret'
    await password.trigger('input')
    await wrapper.get('form').trigger('submit')
    expect(wrapper.emitted('setup')).toEqual([['printed-token', 'new-secret']])
  })

  it('keeps the guidance lines and shows the error inside the card in either single-card mode', () => {
    const login = mount(LoginPanel, { props: { error: '密码错误' } })
    expect(login.find('#fd-login-form').exists()).toBe(true)
    expect(login.find('#fd-setup-form').exists()).toBe(false)
    expect(login.get('[data-card="login"] .fd-hint').text()).toBe(LOGIN_HINT_TEXT)
    expect(login.get('[data-card="login"]').element.contains(login.get('[data-testid="login-error"]').element)).toBe(true)
    expect(login.get('[data-testid="login-error"]').text()).toBe('密码错误')

    const setup = mount(LoginPanel, { props: { initialMode: 'setup', error: '密码错误' } })
    expect(setup.find('#fd-setup-form').exists()).toBe(true)
    expect(setup.find('#fd-login-form').exists()).toBe(false)
    expect(setup.findAll('.fd-hint').map((hint) => hint.text())).toEqual([
      SETUP_TOKEN_HINT_TEXT,
      SETUP_TOKEN_FILE_HINT_TEXT,
    ])
    expect(setup.get('[data-testid="setup-token-file-hint"]').text()).toBe(SETUP_TOKEN_FILE_HINT_TEXT)
    expect(setup.get('[data-card="setup"]').element.contains(setup.get('[data-testid="login-error"]').element)).toBe(true)
    expect(setup.get('[data-testid="login-error"]').text()).toBe('密码错误')
  })

  it('renders the supplied error text', () => {
    const wrapper = mount(LoginPanel, { props: { error: '密码错误' } })
    expect(wrapper.get('[role="alert"]').text()).toBe('密码错误')
  })
})
