import { describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import JoinDevicePage from './JoinDevicePage.vue'
import type { TokenView } from '../api'

const tokens: TokenView[] = [
  { token_id: 'abcdefgh-1234', created_at: 1_800_000_000_000, used_at: null },
  { token_id: 'usedused-5678', created_at: 1_800_000_000_000, used_at: 1_800_000_100_000 },
]

const baseProps = { tokens: [], loading: false, hubUrl: 'ws://127.0.0.1:8080' }

function withClipboard(writeText: (text: string) => Promise<void>) {
  Object.defineProperty(navigator, 'clipboard', {
    configurable: true,
    value: { writeText: vi.fn(writeText) },
  })
  return vi.mocked(navigator.clipboard.writeText)
}

describe('JoinDevicePage', () => {
  it('derives the join and install commands from the Hub URL instead of a hardcoded host', () => {
    const wrapper = mount(JoinDevicePage, {
      props: { ...baseProps, hubUrl: 'wss://hub.example:8443' },
    })
    expect(wrapper.get('[data-join-command]').text()).toBe(
      'fdnode join --hub wss://hub.example:8443 --token <token>',
    )
    // FD-09: one install command per platform, behind the platform switch;
    // the duplicated quick cards are gone from the DOM.
    expect(wrapper.findAll('[data-join-install-command]')).toHaveLength(1)
    expect(wrapper.get('[data-join-install-command]').text()).toBe(
      'curl -fsSL "https://hub.example:8443/install.sh" | bash -s -- --hub "https://hub.example:8443"',
    )
    expect(wrapper.find('[data-join-install-unix]').exists()).toBe(false)
    expect(wrapper.find('[data-join-install-windows]').exists()).toBe(false)
  })

  it('keeps installer URLs on the HTTP origin when the Hub URL carries the /ws path', () => {
    const wrapper = mount(JoinDevicePage, {
      props: { ...baseProps, hubUrl: 'ws://43.143.25.7:3002/ws', feedback: 'plain-token' },
    })
    expect(wrapper.get('[data-join-command]').text()).toBe(
      'fdnode join --hub ws://43.143.25.7:3002/ws --token plain-token',
    )
    expect(wrapper.get('[data-join-install-command]').text()).toBe(
      'curl -fsSL "http://43.143.25.7:3002/install.sh" | bash -s -- --hub "http://43.143.25.7:3002"',
    )
    expect(wrapper.get('[data-join-prompt]').text()).toContain('ws://43.143.25.7:3002/ws')
    expect(wrapper.get('[data-join-prompt]').text()).toContain('http://43.143.25.7:3002/install.sh')
  })

  it('renders the one-time token into the join command exactly once while feedback is present', async () => {
    const wrapper = mount(JoinDevicePage, { props: baseProps })
    expect(wrapper.find('[data-join-token-generated]').exists()).toBe(false)
    expect(wrapper.get('[data-join-command]').text()).toContain('--token <token>')

    await wrapper.setProps({ feedback: 'plain-token' })
    expect(wrapper.get('[data-join-token-generated]').text()).toContain('只显示这一次')
    expect(wrapper.get('[data-join-command]').text()).toBe(
      'fdnode join --hub ws://127.0.0.1:8080 --token plain-token',
    )

    await wrapper.setProps({ feedback: undefined })
    expect(wrapper.find('[data-join-token-generated]').exists()).toBe(false)
    expect(wrapper.text()).not.toContain('plain-token')
    expect(wrapper.get('[data-join-command]').text()).toContain('--token <token>')
  })

  it('shows human-facing installer commands without embedding a token', async () => {
    const wrapper = mount(JoinDevicePage, {
      props: { ...baseProps, hubUrl: 'wss://hub.example:8443', feedback: 'plain-token' },
    })
    const unixCommand = wrapper.get('[data-join-install-command]').text()

    expect(unixCommand).toBe(
      'curl -fsSL "https://hub.example:8443/install.sh" | bash -s -- --hub "https://hub.example:8443"',
    )
    expect(unixCommand).not.toContain('plain-token')
    expect(unixCommand).not.toContain('--token')
    expect(unixCommand).not.toContain('wss://')
    expect(wrapper.find('[data-join-install-unix]').exists()).toBe(false)
    expect(wrapper.get('[data-join-command]').text()).toContain('plain-token')

    const fresh = mount(JoinDevicePage, {
      props: { ...baseProps, hubUrl: 'ws://127.0.0.1:8080' },
    })
    expect(fresh.get('[data-join-install-command]').text()).toBe(
      'curl -fsSL "http://127.0.0.1:8080/install.sh" | bash -s -- --hub "http://127.0.0.1:8080"',
    )
  })

  it('switches the selected installation command to PowerShell', async () => {
    const wrapper = mount(JoinDevicePage, {
      props: { ...baseProps, hubUrl: 'wss://hub.example:8443', feedback: 'plain-token' },
    })
    expect(wrapper.get('[data-install-platform-unix]').attributes('aria-pressed')).toBe('true')
    expect(wrapper.get('[data-install-platform-windows]').attributes('aria-pressed')).toBe('false')

    await wrapper.get('[data-install-platform-windows]').trigger('click')
    expect(wrapper.get('[data-install-platform-windows]').attributes('aria-pressed')).toBe('true')
    expect(wrapper.get('[data-install-platform-unix]').attributes('aria-pressed')).toBe('false')
    expect(wrapper.get('[data-join-install-command]').text()).toBe(
      'irm "https://hub.example:8443/install.ps1" | iex; Install-Fdnode -Hub "https://hub.example:8443" -Token plain-token',
    )

    await wrapper.get('[data-install-platform-unix]').trigger('click')
    expect(wrapper.get('[data-join-install-command]').text()).toContain('/install.sh')
  })

  it('gives an agent a copyable prompt with no credential', async () => {
    const writeText = withClipboard(async () => {})
    const wrapper = mount(JoinDevicePage, {
      props: { ...baseProps, hubUrl: 'wss://hub.example:8443', feedback: 'plain-token' },
    })
    const prompt = wrapper.get('[data-join-prompt]').text()

    expect(prompt).toContain('请在当前设备执行以下命令完成 Foundry 接入：')
    expect(prompt).toContain('fdnode join --hub wss://hub.example:8443 --token plain-token')
    expect(prompt).toContain('不要保存令牌')

    await wrapper.get('[data-join-copy-prompt]').trigger('click')
    await flushPromises()
    expect(writeText).toHaveBeenCalledWith(
      '请在当前设备执行以下命令完成 Foundry 接入：\n'
      + '1. curl -fsSL "https://hub.example:8443/install.sh" | bash -s -- --hub "https://hub.example:8443"\n'
      + '2. fdnode join --hub wss://hub.example:8443 --token plain-token\n'
      + '完成后只回报：设备 ID、是否在线、是否发现 agent。不要保存令牌。',
    )
    expect(wrapper.get('[data-join-copied="prompt"]').text()).toBe('已复制')
  })

  it('follows the platform toggle in the agent prompt and never fabricates a token', async () => {
    const wrapper = mount(JoinDevicePage, {
      props: { ...baseProps, hubUrl: 'wss://hub.example:8443' },
    })
    // No one-time token yet: the join step must not present `<token>` as runnable.
    let prompt = wrapper.get('[data-join-prompt]').text()
    expect(prompt).toContain('install.sh')
    expect(prompt).not.toContain('--token <token>')
    expect(prompt).toContain('页面生成一次性令牌后')

    await wrapper.get('[data-install-platform-windows]').trigger('click')
    prompt = wrapper.get('[data-join-prompt]').text()
    expect(prompt).toContain('install.ps1')
    expect(prompt).not.toContain('<token>')
    expect(prompt).toContain('页面生成一次性令牌后')
    expect(prompt).not.toContain('install.sh')
    expect(prompt).toContain('不要保存令牌')
  })

  it('shows an uninstall command that only clears local files', async () => {
    const writeText = withClipboard(async () => {})
    const wrapper = mount(JoinDevicePage, {
      props: { ...baseProps, hubUrl: 'wss://hub.example:8443' },
    })
    const card = wrapper.get('[data-join-uninstall-command]')
    expect(card.text()).toContain('/uninstall.sh')
    expect(wrapper.text()).toContain('不删 Hub 设备记录')

    await wrapper.get('[data-join-copy-uninstall]').trigger('click')
    await flushPromises()
    expect(writeText).toHaveBeenCalledWith('curl -fsSL "https://hub.example:8443/uninstall.sh" | bash -s')
    expect(wrapper.get('[data-join-copied="uninstall"]').text()).toBe('已复制')

    await wrapper.get('[data-install-platform-windows]').trigger('click')
    expect(wrapper.get('[data-join-uninstall-command]').text()).toContain('/uninstall.ps1')
    expect(wrapper.get('[data-join-uninstall-command]').text()).toContain('Uninstall-Fdnode')
  })

  it('tracks the installer copy independently from the join command', async () => {
    const writeText = withClipboard(async () => {})
    const wrapper = mount(JoinDevicePage, {
      props: { ...baseProps, feedback: 'plain-token' },
    })
    const expectedInstall = 'curl -fsSL "http://127.0.0.1:8080/install.sh" | bash -s -- --hub "http://127.0.0.1:8080"'
    expect(wrapper.get('[data-join-install-command]').text()).toBe(expectedInstall)

    await wrapper.get('[data-join-copy-install]').trigger('click')
    await flushPromises()
    expect(writeText).toHaveBeenCalledWith(expectedInstall)
    expect(wrapper.get('[data-join-copied="install"]').text()).toBe('已复制')
    expect(wrapper.find('[data-join-copied="join"]').exists()).toBe(false)

    await wrapper.get('[data-join-copy-join]').trigger('click')
    await flushPromises()
    expect(writeText.mock.calls.at(-1)).toEqual(['fdnode join --hub ws://127.0.0.1:8080 --token plain-token'])
    expect(wrapper.find('[data-join-copied="install"]').exists()).toBe(false)
    expect(wrapper.get('[data-join-copied="join"]').text()).toBe('已复制')
  })

  it('copies each command and reports which one happened', async () => {
    const writeText = withClipboard(async () => {})
    const wrapper = mount(JoinDevicePage, { props: baseProps })
    const expectedUnix = 'curl -fsSL "http://127.0.0.1:8080/install.sh" | bash -s -- --hub "http://127.0.0.1:8080"'
    expect(wrapper.get('[data-join-install-command]').text()).toBe(expectedUnix)

    await wrapper.get('[data-join-copy-install]').trigger('click')
    await flushPromises()
    expect(writeText).toHaveBeenCalledWith(expectedUnix)
    expect(wrapper.get('[data-join-copied="install"]').text()).toBe('已复制')
    expect(wrapper.find('[data-join-copied="join"]').exists()).toBe(false)

    await wrapper.get('[data-join-copy-join]').trigger('click')
    await flushPromises()
    expect(writeText).toHaveBeenCalledWith('fdnode join --hub ws://127.0.0.1:8080 --token <token>')
    expect(wrapper.get('[data-join-copied="join"]').text()).toBe('已复制')
    expect(wrapper.find('[data-join-copied="install"]').exists()).toBe(false)
  })

  it('copies the Windows installer command after switching platform', async () => {
    const writeText = withClipboard(async () => {})
    const wrapper = mount(JoinDevicePage, {
      props: { ...baseProps, hubUrl: 'wss://hub.example:8443' },
    })
    const expectedWindows = 'irm "https://hub.example:8443/install.ps1" | iex; Install-Fdnode -Hub "https://hub.example:8443" -Token <token>'
    await wrapper.get('[data-install-platform-windows]').trigger('click')
    expect(wrapper.get('[data-join-install-command]').text()).toBe(expectedWindows)

    await wrapper.get('[data-join-copy-install]').trigger('click')
    await flushPromises()
    expect(writeText).toHaveBeenCalledWith(expectedWindows)
    expect(wrapper.get('[data-join-copied="install"]').text()).toBe('已复制')
    expect(wrapper.find('[data-join-copied="install-windows"]').exists()).toBe(false)
    expect(wrapper.find('[data-join-copied="install-unix"]').exists()).toBe(false)
  })

  it('keeps the command selected for a manual copy when the clipboard write is rejected and execCommand refuses', async () => {
    withClipboard(async () => {
      throw new Error('denied')
    })
    // Refused everywhere the APIs can be refused: the text stays selected
    // for a manual Ctrl+C instead of a silent no-op.
    Object.defineProperty(document, 'execCommand', { configurable: true, value: vi.fn(() => false) })
    const wrapper = mount(JoinDevicePage, { props: baseProps })
    await wrapper.get('[data-join-copy-join]').trigger('click')
    await flushPromises()

    expect(wrapper.get('[data-join-copy-error]').text()).toBe('已选中，请按 Ctrl+C 复制')
    expect(wrapper.find('[data-join-copied="join"]').exists()).toBe(false)
    const textarea = document.body.querySelector('textarea')
    expect((textarea as HTMLTextAreaElement | null)?.value).toContain('fdnode join --hub ws://127.0.0.1:8080')
    document.body.innerHTML = ''
  })

  it('copies through execCommand when the clipboard API is absent (HTTP)', async () => {
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: undefined })
    const execCommand = vi.fn((command: string) => command === 'copy')
    Object.defineProperty(document, 'execCommand', { configurable: true, value: execCommand })
    const wrapper = mount(JoinDevicePage, { props: baseProps })

    await wrapper.get('[data-join-copy-join]').trigger('click')
    await flushPromises()

    expect(execCommand).toHaveBeenCalledWith('copy')
    expect(wrapper.get('[data-join-copied="join"]').text()).toBe('已复制')
    expect(wrapper.find('[data-join-copy-error]').exists()).toBe(false)
  })

  it('leaves the command selected with a Ctrl+C hint when no copy API works', async () => {
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: undefined })
    Object.defineProperty(document, 'execCommand', { configurable: true, value: undefined })
    const wrapper = mount(JoinDevicePage, { props: baseProps })

    await expect(wrapper.get('[data-join-copy-join]').trigger('click')).resolves.toBeUndefined()
    await flushPromises()

    expect(wrapper.get('[data-join-copy-error]').text()).toBe('已选中，请按 Ctrl+C 复制')
    expect(wrapper.find('[data-join-copied="join"]').exists()).toBe(false)
    const textarea = document.body.querySelector('textarea')
    expect(textarea).not.toBeNull()
    expect((textarea as HTMLTextAreaElement | null)?.value).toContain('fdnode join --hub ws://127.0.0.1:8080')
    document.body.innerHTML = ''
  })

  it('reports a manual-copy error when creating the fallback textarea fails', async () => {
    // copyText returns 'failed' only when document.createElement throws;
    // the page must surface the manual-copy wording instead of a silent
    // no-op or a false copied state.
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: undefined })
    const original = document.createElement.bind(document)
    const createSpy = vi.spyOn(document, 'createElement').mockImplementation(((tag: string, ...rest: unknown[]) => {
      if (tag === 'textarea') throw new Error('createElement refused')
      return (original as (t: string, ...r: unknown[]) => HTMLElement)(tag, ...rest)
    }) as typeof document.createElement)
    try {
      const wrapper = mount(JoinDevicePage, { props: baseProps })
      await wrapper.get('[data-join-copy-join]').trigger('click')
      await flushPromises()
      expect(wrapper.get('[data-join-copy-error]').text()).toBe('复制失败，请手动选中')
      expect(wrapper.find('[data-join-copied="join"]').exists()).toBe(false)
      wrapper.unmount()
    } finally {
      createSpy.mockRestore()
    }
  })

  it('asks before revoking and only then calls back', async () => {
    const wrapper = mount(JoinDevicePage, { props: { ...baseProps, tokens } })

    await wrapper.get('[data-join-revoke]').trigger('click')
    expect(wrapper.find('[data-join-revoke-confirm]').exists()).toBe(true)
    expect(wrapper.emitted('revoke')).toBeUndefined()

    await wrapper.get('[data-join-revoke-confirm]').trigger('click')
    expect(wrapper.emitted('revoke')).toEqual([['abcdefgh-1234']])
    expect(wrapper.find('[data-join-revoke-confirm]').exists()).toBe(false)
  })

  it('cancels a pending revoke without calling the Hub', async () => {
    const wrapper = mount(JoinDevicePage, { props: { ...baseProps, tokens } })
    await wrapper.get('[data-join-revoke]').trigger('click')
    await wrapper.get('[data-join-revoke-cancel]').trigger('click')

    expect(wrapper.emitted('revoke')).toBeUndefined()
    expect(wrapper.find('[data-join-revoke-confirm]').exists()).toBe(false)
    expect(wrapper.findAll('[data-join-revoke]')).toHaveLength(2)
  })

  it('counts only unused tokens, marks the used one and hides the raw id', () => {
    const wrapper = mount(JoinDevicePage, { props: { ...baseProps, tokens } })
    expect(wrapper.text()).toContain('未使用的令牌 1 个')
    expect(wrapper.get('[data-join-token-row]').text()).toContain('abcdefgh')
    expect(wrapper.text()).not.toContain('abcdefgh-1234')
    expect(wrapper.findAll('[data-join-token-row]')[1]?.text()).toContain('已使用')
  })

  it('emits create and shows an empty state before the first token', async () => {
    const wrapper = mount(JoinDevicePage, { props: baseProps })
    expect(wrapper.get('[data-join-empty]').text()).toContain('还没有令牌')
    await wrapper.get('[data-join-generate]').trigger('click')
    expect(wrapper.emitted('create')).toHaveLength(1)
  })

  it('separates the loading, error and retryable branches', async () => {
    const loading = mount(JoinDevicePage, { props: { ...baseProps, loading: true } })
    expect(loading.get('[data-join-loading]').text()).toBe('加载中…')
    expect(loading.find('[data-join-command]').exists()).toBe(false)

    const failing = mount(JoinDevicePage, {
      props: { ...baseProps, error: '读取令牌失败：HTTP 500', tokens },
    })
    expect(failing.get('[data-join-error]').text()).toContain('读取令牌失败：HTTP 500')
    await failing.get('[data-join-retry]').trigger('click')
    expect(failing.emitted('retry')).toHaveLength(1)

    const dismissed = mount(JoinDevicePage, {
      props: { ...baseProps, error: '撤销令牌失败：未找到该令牌', retryable: false },
    })
    expect(dismissed.find('[data-join-retry]').exists()).toBe(false)
    await dismissed.get('[data-join-dismiss-error]').trigger('click')
    expect(dismissed.emitted('dismiss')).toHaveLength(1)
    expect(dismissed.emitted('retry')).toBeUndefined()
  })
})
