import { flushPromises, mount } from '@vue/test-utils'
import { EditorView } from '@codemirror/view'
import { describe, expect, it } from 'vitest'
import CodeEditor from '../src/components/CodeEditor.vue'

describe('code editor', () => {
  it('mounts, syncs, emits changes and runs on Ctrl+Enter', async () => {
    const wrapper = mount(CodeEditor, { props: { modelValue: 'SELECT 1', language: 'sql', testId: 'editor' }, attachTo: document.body })
    expect(wrapper.find('[data-test="editor"]').exists()).toBe(true)
    expect(wrapper.text()).toContain('SELECT 1')

    const dom = wrapper.get('[data-test="editor"]').element as HTMLElement
    const view = EditorView.findFromDOM(dom)
    expect(view).not.toBeNull()
    view!.dispatch({ changes: { from: 0, to: view!.state.doc.length, insert: 'SELECT 2' } })
    await flushPromises()
    expect(wrapper.emitted('update:modelValue')?.at(-1)).toEqual(['SELECT 2'])

    await wrapper.setProps({ modelValue: 'SELECT 3' })
    expect(view!.state.doc.toString()).toBe('SELECT 3')

    await wrapper.get('.cm-content').trigger('keydown', { key: 'Enter', ctrlKey: true })
    expect(wrapper.emitted('run')).toHaveLength(1)
    wrapper.unmount()
  })

  it('renders read-only text editors', () => {
    const wrapper = mount(CodeEditor, { props: { modelValue: 'hello', language: 'text', readonly: true, testId: 'readonly' }, attachTo: document.body })
    expect(wrapper.get('[data-test="readonly"] .cm-content').attributes('contenteditable')).toBe('false')
    expect(wrapper.text()).toContain('hello')
    wrapper.unmount()
  })
})
