import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import BrandMark from './BrandMark.vue'

describe('BrandMark', () => {
  it('renders a decorative 24-unit mark at the requested size', () => {
    const wrapper = mount(BrandMark, { props: { size: 20 } })
    const svg = wrapper.get('svg.fd-brand__mark')

    expect(svg.attributes('width')).toBe('20')
    expect(svg.attributes('height')).toBe('20')
    expect(svg.attributes('viewBox')).toBe('0 0 24 24')
    // 装饰图形：不能被读屏念成一段无意义的 path。
    expect(svg.attributes('aria-hidden')).toBe('true')
    // accent 圆角方底 + 切割 F 字形：底块一件、F 字形一条路径。
    expect(svg.findAll('rect').length).toBe(1)
    expect(svg.findAll('path').length).toBe(1)
    // 字标与图形同框渲染时，图形自身不带文本（text() 契约仍只剩 FOUNDRY）。
    expect(svg.text()).toBe('')
  })

  it('defaults to the rail size', () => {
    const wrapper = mount(BrandMark)
    expect(wrapper.get('svg').attributes('width')).toBe('20')
  })
})
