<script setup lang="ts">
import { DEVICE_STATUS_OFFLINE, DEVICE_STATUS_ONLINE, type DeviceView } from '../device-status'

const STATUS_PRESENTATION = {
  [DEVICE_STATUS_ONLINE]: { label: '在线', className: 'fd-status--online' },
  [DEVICE_STATUS_OFFLINE]: { label: '离线', className: 'fd-status--offline' },
} as const

defineProps<{
  devices: DeviceView[]
  loading: boolean
  error?: string
}>()

/** The owner re-runs its fetch; this component never fetches on its own. */
const emit = defineEmits<{ retry: [] }>()
</script>

<template>
  <section
    class="fd-card"
    aria-labelledby="fd-device-title"
  >
    <h2
      id="fd-device-title"
      class="fd-card__title"
    >
      设备
    </h2>

    <div
      v-if="error"
      class="fd-error-block"
      :aria-busy="loading"
    >
      <p
        class="fd-error"
        role="alert"
      >
        读取设备失败：{{ error }}
      </p>
      <button
        class="fd-button fd-button--quiet"
        type="button"
        :disabled="loading"
        :aria-busy="loading"
        @click="emit('retry')"
      >
        重试
      </button>
    </div>
    <p
      v-else-if="loading"
      class="fd-empty"
    >
      加载中…
    </p>
    <p
      v-else-if="devices.length === 0"
      class="fd-empty"
    >
      还没有设备接入，运行 fdcli 接入
    </p>
    <div
      v-else
      class="fd-table-wrap"
    >
      <table class="fd-table">
        <thead>
          <tr>
            <th scope="col">
              设备 ID
            </th>
            <th scope="col">
              状态
            </th>
            <th scope="col">
              最近心跳
            </th>
            <th scope="col">
              首次接入
            </th>
          </tr>
        </thead>
        <tbody>
          <tr
            v-for="device in devices"
            :key="device.node_id"
          >
            <td class="fd-table__id">
              {{ device.node_id }}
            </td>
            <td>
              <span
                class="fd-status"
                :class="STATUS_PRESENTATION[device.status].className"
              >
                <span
                  class="fd-status-dot"
                  aria-hidden="true"
                />
                <span>{{ STATUS_PRESENTATION[device.status].label }}</span>
              </span>
            </td>
            <td class="fd-table__time">
              {{ device.last_heartbeat }}
            </td>
            <td class="fd-table__time">
              {{ device.created_at }}
            </td>
          </tr>
        </tbody>
      </table>
    </div>
  </section>
</template>
