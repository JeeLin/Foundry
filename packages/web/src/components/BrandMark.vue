<script setup lang="ts">
/**
 * Foundry mark: a bold F cut from two stacked casting bars inside an
 * accent rounded square. The tile takes the theme accent; the glyph takes
 * the accent-on colour, so it stays legible in all three themes without
 * hard-coded colours. Decorative only — the wordmark beside it carries
 * the accessible text.
 */
withDefaults(defineProps<{ size?: number }>(), { size: 20 })
</script>

<template>
  <svg
    class="fd-brand__mark"
    :width="size"
    :height="size"
    viewBox="0 0 24 24"
    aria-hidden="true"
    focusable="false"
  >
    <rect
      x="1"
      y="1"
      width="22"
      height="22"
      rx="5"
      class="fd-brand-mark__tile"
    />
    <path
      d="M8 5.5h9v3h-5.5v3H16v3h-4.5v4H8z"
      class="fd-brand-mark__glyph"
    />
  </svg>
</template>

<style scoped>
.fd-brand-mark__tile {
  fill: var(--fd-accent);
}

.fd-brand-mark__glyph {
  fill: var(--fd-accent-on);
}
</style>
