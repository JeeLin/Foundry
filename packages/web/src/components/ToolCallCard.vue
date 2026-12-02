<script setup lang="ts">
import { computed } from 'vue'
import type { ToolCallView } from '../api'
import { toCardModel } from '../tool-call'

interface Props {
  call: ToolCallView
}

const props = defineProps<Props>()

const model = computed(() => toCardModel(props.call))
</script>

<template>
  <article
    class="fd-toolcall"
    :data-state="props.call.state"
  >
    <header class="fd-toolcall__header">
      <span class="fd-toolcall__name">{{ model.toolName }}</span>
      <span
        class="fd-toolcall__outcome"
        :class="`fd-toolcall__outcome--${model.outcomeTone}`"
      >{{ model.outcome }}</span>
      <span
        class="fd-toolcall__duration"
        data-field="duration"
      >{{ model.duration }}</span>
    </header>
    <dl class="fd-toolcall__body">
      <dt>输入</dt>
      <dd data-field="input">
        {{ model.input }}
      </dd>
      <dt>输出</dt>
      <dd data-field="output">
        {{ model.output }}
      </dd>
    </dl>
  </article>
</template>
