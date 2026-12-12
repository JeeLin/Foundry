import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import NavIcon from './NavIcon.vue'

const NAMES = ['home', 'conversation', 'agent'] as const

describe('NavIcon', () => {
  it('draws a distinct glyph for every navigation name', () => {
    const shapes = NAMES.map((name) => {
      const wrapper = mount(NavIcon, { props: { name } })
      const svg = wrapper.get('svg.fd-icon')
      expect(svg.attributes('aria-hidden')).toBe('true')
      expect(svg.attributes('stroke-width')).toBe('1.5')
      // 图形必须真的画出来：空 svg 会让 siderail 图标呈现为空白占位。
      expect(svg.findAll('path,rect').length).toBeGreaterThan(0)
      return svg.html()
    })

    expect(new Set(shapes).size).toBe(NAMES.length)
  })
})
