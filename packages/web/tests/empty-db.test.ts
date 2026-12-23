import { flushPromises, mount } from '@vue/test-utils'
import { describe, expect, it, vi } from 'vitest'
import App from '../src/App.vue'
import { TOAST_MS } from '../src/app'

function json(body: unknown): Response {
  return new Response(JSON.stringify(body), { status: 200, headers: { 'content-type': 'application/json' } })
}

function stubEmptyApi(): void {
  vi.stubGlobal('fetch', vi.fn(async (url: string) => {
    if (url === '/api/auth/state') return json({ needs_setup: false, authenticated: true })
    if (url === '/api/projects') return json({ projects: [], stats: { running: 0, pending_decision: 0, pending_acceptance: 0, recent_failed: 0 }, tasks: [] })
    if (url === '/api/sessions') return json([])
    if (url === '/api/registry') return json([])
    return json([])
  }))
}

describe('empty database state', () => {
  it('shows no fake environments or demo data and explains missing environment', async () => {
    vi.useFakeTimers()
    try {
      stubEmptyApi()
      const wrapper = mount(App)
      await flushPromises()

      // Expire each toast before the next action so every assertion can only
      // be satisfied by the action directly before it.
      const expectToast = async (text: string): Promise<void> => {
        expect(wrapper.get('[data-test="toast"]').text()).toContain(text)
        vi.advanceTimersByTime(TOAST_MS)
        await flushPromises()
        expect(wrapper.find('[data-test="toast"]').exists()).toBe(false)
      }

      expect(wrapper.text()).not.toContain('主环境')
      expect(wrapper.text()).not.toContain('家庭实验室')
      expect(wrapper.text()).not.toContain('实验沙箱')
      expect(wrapper.findAll('[data-test="rail-environment"]')).toHaveLength(0)
      expect(wrapper.find('.nav-children.session-list').text()).toBe('')

      await wrapper.get('[data-test="rail-environments"]').trigger('click')
      expect(wrapper.findAll('[data-test="view-environments"] .env-card')).toHaveLength(0)
      expect(wrapper.get('[data-test="view-environments"]').text()).toContain('当前：未创建')
      await wrapper.get('[data-test="copy-environment"]').trigger('click')
      await expectToast('请先创建环境')
      await wrapper.get('[data-test="new-resource"]').trigger('click')
      await wrapper.get('[data-test="resource-name"]').setValue('空库资源')
      await wrapper.get('[data-test="form-submit"]').trigger('click')
      await expectToast('请先创建环境')
      await wrapper.get('[data-test="add-config"]').trigger('click')
      await expectToast('请先创建环境')
      await wrapper.get('[data-test="sync-config"]').trigger('click')
      await expectToast('请先创建环境')

      const configCopyButton = wrapper.findAll('button').find((button) => button.text().includes('从其他环境复制配置'))
      if (!configCopyButton) throw new Error('config copy button is missing')
      await configCopyButton.trigger('click')
      await wrapper.get('[data-test="action-submit"]').trigger('click')
      await expectToast('请先创建环境')

      await wrapper.get('[data-test="rail-projects"]').trigger('click')
      await wrapper.get('[data-test="new-project"]').trigger('click')
      await wrapper.get('[data-test="form-name"]').setValue('空库项目')
      await wrapper.get('[data-test="form-submit"]').trigger('click')
      await expectToast('请先创建环境')
      const projectPosts = vi.mocked(fetch).mock.calls.filter(([url, init]) => url === '/api/projects' && (init as { method?: string } | undefined)?.method === 'POST')
      expect(projectPosts).toHaveLength(0)
      await wrapper.get('[data-test="form-cancel"]').trigger('click')

      await wrapper.get('[data-test="rail-notifications"]').trigger('click')
      expect(wrapper.get('[data-test="view-notifications"]').text()).not.toContain('任务 #61 需要审批')
      await wrapper.get('[data-test="rail-more"]').trigger('click')
      await wrapper.get('[data-test="more-audit"]').trigger('click')
      expect(wrapper.get('[data-test="view-audit"]').text()).not.toContain('主环境配置 v12')
      await wrapper.get('[data-test="rail-brand"]').trigger('click')
      await wrapper.get('[data-test="new-session"]').trigger('click')
      await wrapper.get('[data-test="form-name"]').setValue('空库会话')
      await wrapper.get('[data-test="form-submit"]').trigger('click')
      await expectToast('请先接入节点')
    } finally {
      vi.useRealTimers()
    }
  })
})
