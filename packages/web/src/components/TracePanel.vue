<script setup lang="ts">
import { formatDeviceTime, type ConversationEvent } from '../api'
import { MISSING_VALUE, formatDuration, outcomeLabel } from '../tool-call'

interface Props {
  events: ConversationEvent[]
}

const props = defineProps<Props>()
</script>

<template>
  <section
    class="fd-trace"
    data-field="trace-panel"
  >
    <p
      v-if="props.events.length === 0"
      class="fd-state-line"
      data-state="trace-empty"
    >
      这个会话还没有轨迹。
    </p>
    <div
      v-else
      class="fd-table-wrap"
    >
      <table class="fd-table fd-trace__table">
        <caption class="fd-visually-hidden">
          会话轨迹：序号、节点、事件类型、开始与结束时间、耗时、结果、载荷
        </caption>
        <thead>
          <tr>
            <th scope="col">
              序号
            </th>
            <th scope="col">
              节点
            </th>
            <th scope="col">
              类型
            </th>
            <th scope="col">
              开始
            </th>
            <th scope="col">
              结束
            </th>
            <th scope="col">
              耗时
            </th>
            <th scope="col">
              结果
            </th>
            <th scope="col">
              载荷
            </th>
          </tr>
        </thead>
        <tbody>
          <tr
            v-for="event in props.events"
            :key="event.seq"
            :data-seq="event.seq"
            :data-kind="event.kind"
          >
            <td data-field="seq">
              {{ event.seq }}
            </td>
            <td data-field="node">
              {{ event.node_id ?? MISSING_VALUE }}
            </td>
            <td data-field="kind">
              {{ event.kind }}
            </td>
            <td data-field="started-at">
              {{ formatDeviceTime(event.fd_started_at ?? null) }}
            </td>
            <td data-field="finished-at">
              {{ formatDeviceTime(event.fd_finished_at ?? null) }}
            </td>
            <td
              class="fd-toolcall__duration"
              data-field="duration"
            >
              {{ formatDuration(event.fd_started_at ?? null, event.fd_finished_at ?? null) }}
            </td>
            <td data-field="outcome">
              <span class="fd-toolcall__outcome">
                {{ event.tool_call === null ? MISSING_VALUE : outcomeLabel(event.tool_call.state) }}
              </span>
            </td>
            <td data-field="payload">
              <code>{{ event.payload_json ?? MISSING_VALUE }}</code>
            </td>
          </tr>
        </tbody>
      </table>
    </div>
  </section>
</template>

<style scoped>
.fd-trace__table {
  font-variant-numeric: tabular-nums;
}

.fd-trace__table td {
  vertical-align: top;
}

.fd-trace__table td:last-child {
  max-width: 24rem;
  overflow-wrap: anywhere;
}
</style>
