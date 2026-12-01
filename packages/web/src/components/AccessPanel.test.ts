import { mount } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import AccessPanel from './AccessPanel.vue'
import type { TokenView } from '../api'

const HUB_URL = 'ws://127.0.0.1:8787'

function token(overrides: Partial<TokenView> = {}): TokenView {
  return {
    token_id: '0123456789abcdef',
    created_at: Date.UTC(2026, 10, 28, 1, 2, 3),
    used_at: null,
    ...overrides,
  }
}

const originalClipboard = Object.getOwnPropertyDescriptor(navigator, 'clipboard')

function stubClipboard(writeText: (text: string) => Promise<void>): void {
  Object.defineProperty(navigator, 'clipboard', {
    configurable: true,
    value: { writeText },
  })
}

function restoreClipboard(): void {
  if (originalClipboard) {
    Object.defineProperty(navigator, 'clipboard', originalClipboard)
  } else {
    Reflect.deleteProperty(navigator, 'clipboard')
  }
}

describe('AccessPanel', () => {
  beforeEach(() => {
    stubClipboard(async () => undefined)
  })

  afterEach(() => {
    restoreClipboard()
  })

  it('shows the join placeholder and emits create before a token exists', async () => {
    const wrapper = mount(AccessPanel, {
      props: { tokens: [], loading: false, hubUrl: HUB_URL },
    })

    expect(wrapper.text()).toContain('接入一台设备')
    expect(wrapper.get('[data-testid="join-command"]').text()).toBe(
      `fdcli join --hub ${HUB_URL} --token <token>`,
    )
    expect(wrapper.get('[data-testid="cli-command"]').text()).toBe('fdcli')
    expect(wrapper.find('[data-testid="token-generated"]').exists()).toBe(false)
    expect(wrapper.get('[data-testid="access-empty"]').text()).toBe(
      '还没有令牌。点击「生成令牌」创建第一枚。',
    )

    await wrapper.get('[data-testid="generate-token"]').trigger('click')
    expect(wrapper.emitted('create')).toEqual([[]])
  })

  it('uses the one-time token, reports status, counts unused and renders rows', () => {
    const wrapper = mount(AccessPanel, {
      props: {
        tokens: [
          token(),
          token({ token_id: 'fedcba9876543210', used_at: 1_800_000_000_000 }),
        ],
        loading: false,
        feedback: 'one-time-secret',
        hubUrl: HUB_URL,
      },
    })

    expect(wrapper.get('[data-testid="join-command"]').text()).toBe(
      `fdcli join --hub ${HUB_URL} --token one-time-secret`,
    )
    expect(wrapper.get('[data-testid="token-generated"]').attributes('role')).toBe('status')
    expect(wrapper.get('[data-testid="token-generated"]').text()).toBe('令牌已生成，只显示这一次')
    expect(wrapper.text()).toContain('未使用 1 个')
    const rows = wrapper.findAll('[data-testid="token-row"]')
    expect(rows).toHaveLength(2)
    expect(rows[0]?.text()).toContain('01234567')
    expect(rows[0]?.text()).toContain('2026-11-28T01:02:03.000Z')
    expect(rows[1]?.text()).toContain('fedcba98')
    expect(rows[0]?.text()).not.toContain('0123456789abcdef')
  })

  it('emits the full token id when revoking', async () => {
    const wrapper = mount(AccessPanel, {
      props: { tokens: [token()], loading: false, hubUrl: HUB_URL },
    })

    await wrapper.get('[data-testid="token-revoke"]').trigger('click')
    expect(wrapper.emitted('revoke')).toEqual([['0123456789abcdef']])
  })

  it('copies both commands', async () => {
    const writeText = vi.fn(async () => undefined)
    stubClipboard(writeText)
    const wrapper = mount(AccessPanel, {
      props: { tokens: [], loading: false, feedback: 'copy-me', hubUrl: HUB_URL },
    })

    await wrapper.get('[data-testid="copy-join"]').trigger('click')
    await wrapper.get('[data-testid="copy-cli"]').trigger('click')
    expect(writeText).toHaveBeenNthCalledWith(1, `fdcli join --hub ${HUB_URL} --token copy-me`)
    expect(writeText).toHaveBeenNthCalledWith(2, 'fdcli')
    expect(wrapper.find('[data-testid="copy-error"]').exists()).toBe(false)
  })

  it('shows the manual-copy fallback when the clipboard rejects', async () => {
    stubClipboard(async () => {
      throw new Error('denied')
    })
    const wrapper = mount(AccessPanel, {
      props: { tokens: [], loading: false, hubUrl: HUB_URL },
    })

    await wrapper.get('[data-testid="copy-cli"]').trigger('click')
    expect(wrapper.get('[data-testid="copy-error"]').text()).toBe('复制失败，请手动选中')
  })

  it('clears a previous copy failure after a successful copy', async () => {
    let fail = true
    stubClipboard(async () => {
      if (fail) {
        throw new Error('denied')
      }
    })
    const wrapper = mount(AccessPanel, {
      props: { tokens: [], loading: false, hubUrl: HUB_URL },
    })

    await wrapper.get('[data-testid="copy-cli"]').trigger('click')
    expect(wrapper.find('[data-testid="copy-error"]').exists()).toBe(true)
    fail = false
    await wrapper.get('[data-testid="copy-cli"]').trigger('click')
    expect(wrapper.find('[data-testid="copy-error"]').exists()).toBe(false)
  })

  it('shows the loading branch instead of commands', () => {
    const wrapper = mount(AccessPanel, {
      props: { tokens: [], loading: true, hubUrl: HUB_URL },
    })

    expect(wrapper.get('[data-testid="access-loading"]').text()).toBe('加载中…')
    expect(wrapper.find('[data-testid="generate-token"]').exists()).toBe(false)
  })

  it('shows the error branch and emits retry', async () => {
    const wrapper = mount(AccessPanel, {
      props: { tokens: [], loading: false, error: '读取令牌失败：HTTP 500', hubUrl: HUB_URL },
    })

    expect(wrapper.get('[data-testid="access-error"]').text()).toContain('读取令牌失败：HTTP 500')
    expect(wrapper.get('[data-testid="access-error"] [role="alert"]').text()).toContain('读取令牌失败')
    expect(wrapper.find('[data-testid="generate-token"]').exists()).toBe(false)
    await wrapper.get('[data-testid="access-retry"]').trigger('click')
    expect(wrapper.emitted('retry')).toEqual([[]])
  })

  it('hides retry for a non-retryable error', () => {
    const wrapper = mount(AccessPanel, {
      props: {
        tokens: [],
        loading: false,
        error: '生成令牌失败：HTTP 500',
        retryable: false,
        hubUrl: HUB_URL,
      },
    })

    expect(wrapper.find('[data-testid="access-error"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="access-retry"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="access-dismiss-error"]').exists()).toBe(true)
  })
})
