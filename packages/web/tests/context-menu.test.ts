import { flushPromises } from '@vue/test-utils'
import { describe, expect, it, vi } from 'vitest'
import { clickTest, installHub, makeStore, mountApp, sessionFixture } from './helpers'

function rightClick(element: Element): MouseEvent {
  const event = new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 20, clientY: 30 })
  element.dispatchEvent(event)
  return event
}

async function rightClickAndFlush(element: Element): Promise<MouseEvent> {
  const event = rightClick(element)
  await flushPromises()
  return event
}

describe('context menu', () => {
  it('shows a custom menu on workspace right click and keeps native menus for inputs', async () => {
    const clipboard = { writeText: vi.fn(async () => undefined) }
    vi.stubGlobal('navigator', { clipboard })
    installHub({ store: makeStore({ sessions: [sessionFixture()] }) })
    const wrapper = await mountApp()

    const event = await rightClickAndFlush(wrapper.get('[data-test="topbar"]').element)
    expect(event.defaultPrevented).toBe(true)
    expect(wrapper.find('[data-test="context-menu"]').exists()).toBe(true)
    expect((wrapper.get('[data-test="context-menu"]').element as HTMLElement).style.left).toBe('20px')

    await clickTest(wrapper, '[data-test="context-copy-address"]')
    expect(clipboard.writeText).toHaveBeenCalledWith(window.location.href)
    expect(wrapper.find('[data-test="context-menu"]').exists()).toBe(false)

    await rightClickAndFlush(wrapper.get('[data-test="topbar"]').element)
    await clickTest(wrapper, '[data-test="context-reload"]')
    expect(wrapper.find('[data-test="context-menu"]').exists()).toBe(false)

    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    await clickTest(wrapper, '[data-test="rail-settings"]')
    await rightClickAndFlush(wrapper.get('[data-test="topbar"]').element)
    await clickTest(wrapper, '[data-test="context-back-conversation"]')
    expect(wrapper.find('[data-test="view-conversation"]').exists()).toBe(true)

    const input = document.createElement('input')
    document.body.appendChild(input)
    const inputEvent = rightClick(input)
    expect(inputEvent.defaultPrevented).toBe(false)
    expect(wrapper.find('[data-test="context-menu"]').exists()).toBe(false)
    input.remove()

    await rightClickAndFlush(wrapper.get('[data-test="topbar"]').element)
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    await flushPromises()
    expect(wrapper.find('[data-test="context-menu"]').exists()).toBe(false)

    await rightClickAndFlush(wrapper.get('[data-test="topbar"]').element)
    document.dispatchEvent(new MouseEvent('click', { bubbles: true }))
    await flushPromises()
    expect(wrapper.find('[data-test="context-menu"]').exists()).toBe(false)

    wrapper.unmount()
  })
})
