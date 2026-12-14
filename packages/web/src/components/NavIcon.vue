<script lang="ts">
export type NavIconName = 'home' | 'conversation' | 'agent' | 'theme'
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
    <template v-else-if="name === 'theme'">
      <circle
        cx="8"
        cy="8"
        r="5.5"
      />
      <path d="M8 2.5v11M8 2.5a5.5 5.5 0 0 1 0 11z" />
    </template>
  </svg>
</template>
