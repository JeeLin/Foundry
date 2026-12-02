<script setup lang="ts">
/**
 * Foundry mark: a shop floor seen from above. One task enters the dispatcher on
 * the left, the dispatcher fans out to three production cells on the right —
 * one Hub routing work to many devices, which is the product's whole claim.
 *
 * Drawn edge to edge on the 24-unit grid (no dead margin on the right, which at
 * 16px shrank every cell into a smudge). Cells are equal height with a 1.6-unit
 * gap so the row reads as "parallel", not as a progress bar; the middle cell is
 * solid and the outer two are lighter, so the glyph has a centre of mass.
 */
withDefaults(defineProps<{ size?: number }>(), { size: 20 })
</script>

<template>
  <svg
    class="fd-brand__mark"
    :width="size"
    :height="size"
    viewBox="0 0 24 24"
    fill="none"
    aria-hidden="true"
    focusable="false"
  >
    <!-- 派工口 -->
    <rect
      x="1"
      y="8.4"
      width="5.4"
      height="7.2"
      rx="1.4"
      fill="currentColor"
    />
    <!-- 主干 -->
    <path
      d="M6.4 11h3.2v2H6.4z"
      fill="currentColor"
      opacity="0.5"
    />
    <!-- 分派节点 -->
    <rect
      x="9.6"
      y="6.4"
      width="2.6"
      height="11.2"
      rx="1.2"
      fill="currentColor"
      opacity="0.8"
    />
    <!-- 三条支线 -->
    <path
      d="M12.2 6.6h2.2v1.8h-2.2zM12.2 11.1h2.2v1.8h-2.2zM12.2 15.6h2.2v1.8h-2.2z"
      fill="currentColor"
      opacity="0.45"
    />
    <!-- 三个生产单元 -->
    <rect
      x="14.4"
      y="2.2"
      width="8.6"
      height="6"
      rx="1.5"
      fill="currentColor"
      opacity="0.45"
    />
    <rect
      x="14.4"
      y="9"
      width="8.6"
      height="6"
      rx="1.5"
      fill="currentColor"
    />
    <rect
      x="14.4"
      y="15.8"
      width="8.6"
      height="6"
      rx="1.5"
      fill="currentColor"
      opacity="0.7"
    />
  </svg>
</template>
