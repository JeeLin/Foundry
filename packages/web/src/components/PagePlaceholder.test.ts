import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import PagePlaceholder from './PagePlaceholder.vue'

describe('PagePlaceholder', () => {
  it('renders the page title, state line and description', () => {
    const wrapper = mount(PagePlaceholder, {
      props: {
        title: '会话',
        description: '连续工作：从这里继续 Foundry 发起的会话，或导入 agent 原生会话。',
        stateLine: '阶段 0 · 会话页骨架',
        testId: 'sessions-placeholder',
      },
    })
    expect(wrapper.find('[data-page="trace-placeholder"]').exists()).toBe(false)
    expect(wrapper.find('.fd-page--placeholder').exists()).toBe(true)
    expect(wrapper.get('.fd-page__title').text()).toBe('会话')
    expect(wrapper.get('.fd-state-line').text()).toBe('阶段 0 · 会话页骨架')
    expect(wrapper.get('.fd-page__description').text()).toContain('连续工作')
    expect(wrapper.get('.fd-empty__title').text()).toBe('会话页面骨架')
  })
})
