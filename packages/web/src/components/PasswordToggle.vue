<script setup lang="ts">
/** Accessible eye button that flips one password field between hidden and visible. */
defineProps<{
  visible: boolean
}>()
defineEmits<{
  toggle: []
}>()
</script>

<template>
  <button
    class="fd-password-toggle"
    type="button"
    :aria-label="visible ? '隐藏密码' : '显示密码'"
    :aria-pressed="visible"
    @click="$emit('toggle')"
  >
    <svg
      viewBox="0 0 24 24"
      aria-hidden="true"
      focusable="false"
    >
      <path d="M2 12s3.6-6 10-6 10 6 10 6-3.6 6-10 6-10-6-10-6Z" />
      <circle
        cx="12"
        cy="12"
        r="3"
      />
    </svg>
  </button>
</template>
