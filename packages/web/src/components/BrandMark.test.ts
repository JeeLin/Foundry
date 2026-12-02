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
    // 派工口 + 分派节点 + 三个生产单元 + 主干与支线，缺一件图形就塌成色块。
    expect(svg.findAll('rect').length).toBeGreaterThanOrEqual(4)
    expect(svg.findAll('path').length).toBeGreaterThanOrEqual(2)
  })

  it('defaults to the topbar size', () => {
    const wrapper = mount(BrandMark)
    expect(wrapper.get('svg').attributes('width')).toBe('20')
  })
})
