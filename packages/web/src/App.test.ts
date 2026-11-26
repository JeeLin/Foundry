import { mount } from '@vue/test-utils'
import { describe, expect, it } from 'vitest'
import App from './App.vue'

describe('App', () => {
  it('mounts the shell with the product title', () => {
    const wrapper = mount(App)
    expect(wrapper.find('#app-shell').exists()).toBe(true)
    expect(wrapper.find('h1').text()).toBe('AgentFleet')
  })
})
