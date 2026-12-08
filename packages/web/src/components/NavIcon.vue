<script lang="ts">
export type NavIconName = 'home' | 'conversation' | 'agent' | 'device' | 'join'
</script>

<script setup lang="ts">
/**
 * Sidebar glyphs. Kept as one component with a closed name union so a typo is a
 * type error instead of an invisible icon, and so stroke weight stays identical
 * across the rail (16px box, 1.5 stroke, no fills — the Linear/Vercel register).
 */
defineProps<{ name: NavIconName }>()
</script>

<template>
  <svg
    class="fd-icon"
    viewBox="0 0 16 16"
    fill="none"
    stroke="currentColor"
    stroke-width="1.5"
    stroke-linecap="round"
    stroke-linejoin="round"
    aria-hidden="true"
    focusable="false"
  >
    <template v-if="name === 'home'">
      <path d="M2.5 7.2 8 2.5l5.5 4.7" />
      <path d="M4.2 8.4v4.5h7.6V8.4" />
      <path d="M6.8 12.9V9.5h2.4v3.4" />
    </template>
    <template v-else-if="name === 'conversation'">
      <path d="M2.5 4.2A1.7 1.7 0 0 1 4.2 2.5h7.6a1.7 1.7 0 0 1 1.7 1.7v5.1a1.7 1.7 0 0 1-1.7 1.7H6.6L3.4 13.3v-2.3h-.9z" />
    </template>
    <template v-else-if="name === 'agent'">
      <rect
        x="3.5"
        y="4.5"
        width="9"
        height="7"
        rx="2"
      />
      <path d="M8 4.5V2.5M6 8h.01M10 8h.01" />
    </template>
    <template v-else-if="name === 'device'">
      <rect
        x="1.8"
        y="3"
        width="12.4"
        height="8"
        rx="1.4"
      />
      <path d="M5.5 13.5h5" />
    </template>
    <template v-else>
      <path d="M8 2.8v6.4M5.2 6.4 8 9.2l2.8-2.8" />
      <path d="M2.8 11.2v1.2a.8.8 0 0 0 .8.8h8.8a.8.8 0 0 0 .8-.8v-1.2" />
    </template>
  </svg>
</template>
