<script setup lang="ts">
interface Props {
  title: string
  description: string
  stateLine?: string
  testId: string
}

defineProps<Props>()
</script>

<template>
  <div
    class="fd-page fd-page--placeholder"
    :data-page="testId"
  >
    <header class="fd-page__header">
      <h2 class="fd-page__title">
        {{ title }}
      </h2>
      <p class="fd-state-line">
        {{ stateLine }}
      </p>
      <p class="fd-page__description">
        {{ description }}
      </p>
    </header>
    <div class="fd-empty">
      <p class="fd-empty__title">
        {{ title }}页面骨架
      </p>
      <p>这里会承接真实数据与交互。当前先确认页面结构与入口。</p>
    </div>
  </div>
</template>
