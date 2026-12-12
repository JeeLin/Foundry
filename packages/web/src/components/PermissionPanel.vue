<script setup lang="ts">
import { computed } from 'vue'
import type { ConversationEvent } from '../api'
import { MISSING_VALUE } from '../tool-call'

interface Props {
  events?: ConversationEvent[]
}

const props = withDefaults(defineProps<Props>(), { events: () => [] })

const PERMISSION_KIND = 'permission'

/** Read-only: permission answers stay on the node and never reach the Hub. */
const permissionEvents = computed(() =>
  props.events.filter((event) => event.kind.toLowerCase().includes(PERMISSION_KIND)),
)
</script>

<template>
  <section
    class="fd-permissions"
    data-field="permission-panel"
  >
    <p class="fd-permission__title">
      权限请求
    </p>
    <p class="fd-permissions__note">
      本机应答，不经 Hub
    </p>
    <p
      v-if="permissionEvents.length === 0"
      class="fd-permission__empty"
      data-state="permissions-empty"
    >
      暂无权限请求记录
    </p>
    <ul
      v-else
      class="fd-permissions__list"
      data-field="permission-events"
    >
      <li
        v-for="event in permissionEvents"
        :key="event.seq"
        :data-seq="event.seq"
        :data-kind="event.kind"
      >
        <code>{{ event.kind }}</code>
        <span
          class="fd-permissions__node"
          data-field="node"
        >{{ event.node_id ?? MISSING_VALUE }}</span>
        <code
          class="fd-permissions__payload"
          data-field="payload"
        >{{ event.payload_json ?? MISSING_VALUE }}</code>
      </li>
    </ul>
  </section>
</template>

<style scoped>
.fd-permissions {
  border-top: var(--fd-border-width) solid var(--fd-border);
  margin-top: var(--fd-space-3);
  padding-top: var(--fd-space-3);
}

.fd-permissions__note {
  color: var(--fd-text-muted);
  font-size: var(--fd-font-xs);
}

.fd-permissions__list {
  display: grid;
  gap: var(--fd-space-2);
  margin: 0;
  padding: 0;
  list-style: none;
}

.fd-permissions__list li {
  display: grid;
  gap: 0.125rem;
  min-width: 0;
}

.fd-permissions__node,
.fd-permissions__payload {
  color: var(--fd-text-muted);
  font-size: var(--fd-font-xs);
  overflow-wrap: anywhere;
}
</style>
