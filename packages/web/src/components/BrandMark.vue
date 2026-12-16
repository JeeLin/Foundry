<script setup lang="ts">
/**
 * Foundry mark: a crucible pouring a molten stream into a mould cavity
 * that resolves into a bold F — raw work in, finished project out. The
 * tile takes the theme accent; the glyph takes the accent-on colour, so
 * it stays legible in all three themes without hard-coded colours.
 * Decorative only — the wordmark beside it carries the accessible text.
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
      rx="5.5"
      class="fd-brand-mark__tile"
    />
    <path
      d="M6 4h5.5v1.6H9.7v4.2h3.4v1.6H9.7v1.9h1.8v1.6H6z"
      class="fd-brand-mark__glyph fd-brand-mark__stream"
    />
    <path
      d="M13.4 6.2h5.1v2.4h-2.7v2h1.9v2.2h-1.9v3.9h-2.4z"
      class="fd-brand-mark__glyph fd-brand-mark__mould"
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
