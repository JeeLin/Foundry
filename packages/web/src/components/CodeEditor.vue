<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { basicSetup } from 'codemirror'
import { sql } from '@codemirror/lang-sql'
import { EditorView } from '@codemirror/view'

const props = withDefaults(defineProps<{
  modelValue: string
  language?: 'sql' | 'text'
  readonly?: boolean
  testId?: string
}>(), { language: 'text', readonly: false, testId: 'code-editor' })

const emit = defineEmits<{
  'update:modelValue': [value: string]
  run: []
}>()

const host = ref<HTMLElement | null>(null)
let view: EditorView | null = null

function onKeydown(event: KeyboardEvent): void {
  if ((event.ctrlKey || event.metaKey) && event.key === 'Enter') {
    event.preventDefault()
    emit('run')
  }
}

onMounted(() => {
  if (!host.value) return
  host.value.addEventListener('keydown', onKeydown)
  view = new EditorView({
    parent: host.value,
    doc: props.modelValue,
    extensions: [
      basicSetup,
      ...(props.language === 'sql' ? [sql()] : []),
      EditorView.lineWrapping,
      EditorView.editable.of(!props.readonly),
      EditorView.updateListener.of((update) => {
        if (update.docChanged) emit('update:modelValue', update.state.doc.toString())
      }),
      EditorView.theme({
        '&': { backgroundColor: 'var(--surface)', color: 'var(--text)', border: '1px solid var(--border)', borderRadius: '6px', fontSize: '11.5px' },
        '.cm-content': { fontFamily: 'var(--mono)', padding: '8px' },
        '.cm-gutters': { backgroundColor: 'var(--surface)', color: 'var(--faint)', borderRight: '1px solid var(--border-soft)' },
        '&.cm-focused': { outline: '2px solid var(--focus)' },
      }),
    ],
  })
  view.dom.setAttribute('data-test', props.testId)
})

watch(() => props.modelValue, (value) => {
  if (!view) return
  const current = view.state.doc.toString()
  if (current !== value) view.dispatch({ changes: { from: 0, to: current.length, insert: value } })
})

onBeforeUnmount(() => {
  host.value?.removeEventListener('keydown', onKeydown)
  view?.destroy()
  view = null
})
</script>

<template>
  <div ref="host" class="code-editor" />
</template>
