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
  it('derives both commands from the Hub URL instead of a hardcoded host', () => {
    const wrapper = mount(JoinDevicePage, {
      props: { ...baseProps, hubUrl: 'wss://hub.example:8443' },
    })
    expect(wrapper.get('[data-join-command]').text()).toBe(
      'fdcli join --hub wss://hub.example:8443 --token <token>',
    )
    expect(wrapper.get('[data-join-cli]').text()).toBe('fdcli')
  })

  it('puts the one-time plaintext into the command and drops it afterwards', async () => {
    const wrapper = mount(JoinDevicePage, { props: baseProps })
    expect(wrapper.find('[data-join-token-generated]').exists()).toBe(false)
    expect(wrapper.get('[data-join-command]').text()).toContain('<token>')

    await wrapper.setProps({ feedback: 'plain-token' })
    expect(wrapper.get('[data-join-token-generated]').text()).toContain('只显示这一次')
    expect(wrapper.get('[data-join-command]').text()).toContain('--token plain-token')

    // Re-mounting after a refresh is exactly what a page reload looks like.
    const reloaded = mount(JoinDevicePage, { props: baseProps })
    expect(reloaded.find('[data-join-token-generated]').exists()).toBe(false)
    expect(reloaded.get('[data-join-command]').text()).not.toContain('plain-token')
  })

  it('copies each command and reports which one happened', async () => {
    const writeText = withClipboard(async () => {})
    const wrapper = mount(JoinDevicePage, { props: baseProps })

    await wrapper.get('[data-join-copy-cli]').trigger('click')
    await flushPromises()
    expect(writeText).toHaveBeenCalledWith('fdcli')
    expect(wrapper.find('[data-join-copied="cli"]').exists()).toBe(true)
    expect(wrapper.get('[data-join-copied="cli"]').text()).toBe('已复制')
    expect(wrapper.find('[data-join-copied="join"]').exists()).toBe(false)

    await wrapper.get('[data-join-copy-join]').trigger('click')
    await flushPromises()
    expect(writeText).toHaveBeenCalledWith('fdcli join --hub ws://127.0.0.1:8080 --token <token>')
    expect(wrapper.get('[data-join-copied="join"]').text()).toBe('已复制')
    expect(wrapper.find('[data-join-copied="cli"]').exists()).toBe(false)
  })

  it('reports a clipboard failure instead of pretending it worked', async () => {
    withClipboard(async () => {
      throw new Error('denied')
    })
    const wrapper = mount(JoinDevicePage, { props: baseProps })
    await wrapper.get('[data-join-copy-cli]').trigger('click')
    await flushPromises()

    expect(wrapper.get('[data-join-copy-error]').text()).toBe('复制失败，请手动选中')
    expect(wrapper.find('[data-join-copied="cli"]').exists()).toBe(false)
  })

  it('asks before revoking and only then calls back', async () => {
    const wrapper = mount(JoinDevicePage, { props: { ...baseProps, tokens } })

    await wrapper.get('[data-join-revoke]').trigger('click')
    expect(wrapper.find('[data-join-revoke-confirm]').exists()).toBe(true)
    expect(wrapper.emitted('revoke')).toBeUndefined()

    await wrapper.get('[data-join-revoke-confirm]').trigger('click')
    expect(wrapper.emitted('revoke')).toEqual([['abcdefgh-1234']])
    // The confirmation closes itself so a second token cannot be confirmed by accident.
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

  it('counts only unused tokens and marks the used one', () => {
    const wrapper = mount(JoinDevicePage, { props: { ...baseProps, tokens } })
    expect(wrapper.text()).toContain('未使用的令牌 1 个')
    expect(wrapper.get('[data-join-token-row]').text()).toContain('abcdefgh')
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
    // 「返回」是离开错误，不是重试：重试会再打同一个必然失败的请求。
    expect(dismissed.emitted('dismiss')).toHaveLength(1)
    expect(dismissed.emitted('retry')).toBeUndefined()
  })

  it('places the external-access warning beside the token generator, not at page top', () => {
    const plain = mount(JoinDevicePage, { props: baseProps })
    expect(plain.find('[data-join-external-warning]').exists()).toBe(false)

    const exposed = mount(JoinDevicePage, { props: { ...baseProps, externalAccess: true } })
    const warning = exposed.get('[data-join-external-warning]')
    const tokens = exposed.get('[data-join-tokens]')
    const toolbar = exposed.get('[data-join-generate]').element.parentElement

    expect(warning.text()).toContain('HTTPS')
    // The warning must live inside the token generation area, immediately
    // before the row holding the generate button. Moving it back to the page
    // header breaks the parent assertion; parking it far away breaks adjacency.
    expect(warning.element.parentElement).toBe(tokens.element)
    expect(toolbar?.parentElement).toBe(tokens.element)
    expect(warning.element.nextElementSibling).toBe(toolbar)
  })
})
