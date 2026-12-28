<script setup lang="ts">
import { computed, onUnmounted, watch } from 'vue'

type DialogKind = 'info' | 'warning' | 'confirm' | 'danger'

const props = withDefaults(defineProps<{
  open: boolean
  title?: string
  note?: string
  kind?: DialogKind
  test?: string
  closeTest?: string
}>(), { title: '', note: '', kind: 'info', test: undefined, closeTest: 'dialog-close' })

const emit = defineEmits<{ close: [] }>()

function onKeydown(event: KeyboardEvent): void {
  if (event.key === 'Escape') emit('close')
}

watch(() => props.open, (open) => {
  if (open) window.addEventListener('keydown', onKeydown)
  else window.removeEventListener('keydown', onKeydown)
}, { immediate: true })
onUnmounted(() => window.removeEventListener('keydown', onKeydown))

// The mark is decorative; the variant color and the container border carry the
// same meaning for users who cannot see the glyph.
const marks: Record<DialogKind, string> = { info: 'i', warning: '!', confirm: '?', danger: '!' }
const mark = computed(() => marks[props.kind])
</script>

<template>
  <div v-if="open" class="dialog-scrim" data-test="dialog-scrim" @click.self="emit('close')">
    <section class="dialog" :class="`dialog-${kind}`" :data-test="test" role="dialog" aria-modal="true" :aria-label="title">
      <header class="dialog-head">
        <span class="dialog-mark" aria-hidden="true">{{ mark }}</span>
        <h3>{{ title }}</h3>
        <span class="sp"></span>
        <button class="x" :data-test="closeTest" aria-label="关闭" @click="emit('close')">×</button>
      </header>
      <p v-if="note" class="dialog-note">{{ note }}</p>
      <slot />
      <footer v-if="$slots.actions" class="dialog-actions dialog-actions-end">
        <slot name="actions" />
      </footer>
    </section>
  </div>
</template>
