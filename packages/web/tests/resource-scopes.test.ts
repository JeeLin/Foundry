import { flushPromises } from '@vue/test-utils'
import { describe, expect, it } from 'vitest'
import { clickTest, installHub, makeStore, mountApp, resourceFixture } from './helpers'

describe('resource scopes and environment availability', () => {
  it('creates global and node resources and toggles availability from both pages', async () => {
    const store = makeStore()
    const globalResource = resourceFixture(9, 'shared', { environment: '' })
    store.resources = [resourceFixture(1, 'staging-mysql'), globalResource]
    store.environments[0].resources = [resourceFixture(1, 'staging-mysql'), globalResource]
    store.environments[0].available_resources = [
      { resource: globalResource, enabled: true },
      { resource: resourceFixture(1, 'staging-mysql'), enabled: true },
    ]
    const { calls } = installHub({ store })
    const wrapper = await mountApp()

    await wrapper.get('[data-test="rail-resources-details"]').element.setAttribute('open', '')
    expect(wrapper.get('[data-test="rail-resource-env-global"]').text()).toBe('全局')
    expect(wrapper.get('[data-test="rail-resource-global-9"]').text()).toContain('shared')
    expect(wrapper.find('[data-test="rail-resource-9"]').exists()).toBe(false)
    expect(wrapper.get('[data-test="rail-resource-1"]').text()).toContain('staging-mysql')
    await clickTest(wrapper, '[data-test="rail-resource-global-9"]')
    expect(wrapper.get('[data-test="dock"]').text()).toContain('shared')
    await clickTest(wrapper, '[data-test="rail-resources"]')
    await clickTest(wrapper, '[data-test="resource-tab-global"]')
    expect(wrapper.findAll('[data-test="resource-row"]').length).toBe(1)
    expect(wrapper.get('[data-test="resource-scope-label"]').text()).toBe('全局')
    await clickTest(wrapper, '[data-test="resource-open-9"]')
    expect(wrapper.find('[data-test="view-conversation"]').exists()).toBe(true)
    expect(wrapper.get('[data-test="dock"]').text()).toContain('shared')
    await clickTest(wrapper, '[data-test="rail-resources"]')
    await clickTest(wrapper, '[data-test="resource-tab-global"]')
    await clickTest(wrapper, '[data-test="resource-edit-9"]')
    expect((wrapper.get('[data-test="resource-scope-input"]').element as HTMLSelectElement).value).toBe('global')
    await clickTest(wrapper, '[data-test="resource-cancel"]')

    await clickTest(wrapper, '[data-test="resource-tab-work"]')
    await wrapper.get('[data-test="available-resource-9"]').setValue(false)
    await flushPromises()
    expect(store.environments[0].available_resources.find((item) => item.resource.id === 9)?.enabled).toBe(false)
    expect(calls.some((call) => call.url.endsWith('/api/environments/work/available-resources') && call.method === 'PUT')).toBe(true)

    await clickTest(wrapper, '[data-test="rail-environments"]')
    await wrapper.get('[data-test="env-resource-toggle-9"]').setValue(true)
    await flushPromises()
    expect(store.environments[0].available_resources.find((item) => item.resource.id === 9)?.enabled).toBe(true)

    await clickTest(wrapper, '[data-test="rail-resources"]')
    await clickTest(wrapper, '[data-test="resource-new"]')
    await wrapper.get('[data-test="resource-scope-input"]').setValue('global')
    await wrapper.get('[data-test="resource-name-input"]').setValue('shared-2')
    await wrapper.get('[data-test="resource-address-input"]').setValue('shared:1234')
    await clickTest(wrapper, '[data-test="resource-save"]')
    const created = store.resources?.at(-1)
    expect(created?.environment).toBe('')
    expect(created?.fd_node).toBe('')

    await clickTest(wrapper, '[data-test="resource-new"]')
    await wrapper.get('[data-test="resource-scope-input"]').setValue('node')
    await wrapper.get('[data-test="resource-node-input"]').setValue('devbox')
    await wrapper.get('[data-test="resource-name-input"]').setValue('node-db')
    await wrapper.get('[data-test="resource-address-input"]').setValue('node:3306')
    await clickTest(wrapper, '[data-test="resource-save"]')
    const nodeResource = store.resources?.at(-1)
    expect(nodeResource?.environment).toBe('work')
    expect(nodeResource?.fd_node).toBe('devbox')
    expect(wrapper.findAll('[data-test="resource-scope-label"]').some((node) => node.text().includes('节点 · devbox'))).toBe(true)

    await clickTest(wrapper, '[data-test="resource-new"]')
    await wrapper.get('[data-test="resource-scope-input"]').setValue('node')
    await wrapper.get('[data-test="resource-node-input"]').setValue('devbox')
    await wrapper.get('[data-test="resource-node-input"]').setValue('')
    await flushPromises()
    expect((wrapper.get('[data-test="resource-scope-input"]').element as HTMLSelectElement).value).toBe('environment')
    await clickTest(wrapper, '[data-test="resource-cancel"]')
    wrapper.unmount()
  })

  it('opens a global resource without an environment and keeps session opening gated', async () => {
    const store = makeStore({ environments: [] })
    store.resources = [resourceFixture(9, 'shared', { environment: '' })]
    installHub({ store })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-resources"]')
    await clickTest(wrapper, '[data-test="resource-tab-global"]')
    await clickTest(wrapper, '[data-test="resource-open-9"]')
    expect(wrapper.find('[data-test="view-conversation"]').exists()).toBe(true)
    expect(wrapper.get('[data-test="dock"]').text()).toContain('shared')
    await clickTest(wrapper, '[data-test="rail-resources"]')
    await clickTest(wrapper, '[data-test="resource-tab-global"]')
    await clickTest(wrapper, '[data-test="resource-session-9"]')
    expect(wrapper.get('[data-test="toast"]').text()).toContain('请先创建环境')
    wrapper.unmount()
  })
})
