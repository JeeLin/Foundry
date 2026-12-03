import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import PasswordToggle from './PasswordToggle.vue'

describe('PasswordToggle', () => {
  it('shows a "reveal" label and false pressed state while hidden', () => {
    const button = mount(PasswordToggle, { props: { visible: false } })
    const el = button.get('button')
    expect(el.attributes('type')).toBe('button')
    expect(el.attributes('aria-label')).toBe('显示密码')
    expect(el.attributes('aria-pressed')).toBe('false')
    expect(el.get('svg').attributes('aria-hidden')).toBe('true')
  })

  it('shows a "hide" label and true pressed state while visible', () => {
    const button = mount(PasswordToggle, { props: { visible: true } })
    expect(button.get('button').attributes('aria-label')).toBe('隐藏密码')
    expect(button.get('button').attributes('aria-pressed')).toBe('true')
  })

  it('emits toggle on click', async () => {
    const button = mount(PasswordToggle, { props: { visible: false } })
    await button.get('button').trigger('click')
    expect(button.emitted('toggle')).toHaveLength(1)
  })
})
