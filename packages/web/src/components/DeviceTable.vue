<script setup lang="ts">
import { DEVICE_STATUS_OFFLINE, DEVICE_STATUS_ONLINE } from '../device-status'

export interface DeviceView {
  node_id: string
  fingerprint: string
  status: typeof DEVICE_STATUS_ONLINE | typeof DEVICE_STATUS_OFFLINE
  last_heartbeat: string
  created_at: string
}

const STATUS_PRESENTATION = {
  [DEVICE_STATUS_ONLINE]: { label: '在线', className: 'af-status--online' },
  [DEVICE_STATUS_OFFLINE]: { label: '离线', className: 'af-status--offline' },
} as const

defineProps<{
  devices: DeviceView[]
  loading: boolean
  error?: string
}>()
</script>

<template>
  <section
    class="af-card"
    aria-labelledby="af-device-title"
  >
    <h2
      id="af-device-title"
      class="af-card__title"
    >
      设备
    </h2>

    <p
      v-if="error"
      class="af-error"
      role="alert"
    >
      读取设备失败：{{ error }}
    </p>
    <p
      v-else-if="loading"
      class="af-empty"
    >
      加载中…
    </p>
    <p
      v-else-if="devices.length === 0"
      class="af-empty"
    >
      还没有设备接入，运行 afcli 接入
    </p>
    <div
      v-else
      class="af-table-wrap"
    >
      <table class="af-table">
        <thead>
          <tr>
            <th scope="col">
              节点 ID
            </th>
            <th scope="col">
              指纹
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
            <td class="af-table__id">
              {{ device.node_id }}
            </td>
            <td class="af-table__fingerprint">
              {{ device.fingerprint }}
            </td>
            <td>
              <span
                class="af-status"
                :class="STATUS_PRESENTATION[device.status].className"
              >
                <span
                  class="af-status-dot"
                  aria-hidden="true"
                />
                <span>{{ STATUS_PRESENTATION[device.status].label }}</span>
              </span>
            </td>
            <td class="af-table__time">
              {{ device.last_heartbeat }}
            </td>
            <td class="af-table__time">
              {{ device.created_at }}
            </td>
          </tr>
        </tbody>
      </table>
    </div>
  </section>
</template>
