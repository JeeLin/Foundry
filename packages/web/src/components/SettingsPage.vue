<script setup lang="ts">
import { SETTINGS_SECTIONS, type SettingsSection } from '../use-app-settings'

interface Props {
  section: SettingsSection
}

const props = defineProps<Props>()

const emit = defineEmits<{
  (event: 'change-section', section: SettingsSection): void
}>()
</script>

<template>
  <section
    class="fd-page fd-settings"
    data-testid="settings-page"
  >
    <header class="fd-page__header">
      <h1 class="fd-page__title">
        设置
      </h1>
      <p class="fd-page__subtitle">
        设备、agent 与资源都在这里管理，不打断首页的工作流。
      </p>
    </header>
    <div class="fd-settings__layout">
      <nav
        class="fd-settings__nav"
        aria-label="设置分区"
      >
        <button
          v-for="item in SETTINGS_SECTIONS"
          :id="`fd-settings-${item.key}`"
          :key="item.key"
          class="fd-settings__tab"
          type="button"
          :aria-current="props.section === item.key ? 'true' : undefined"
          @click="emit('change-section', item.key)"
        >
          {{ item.label }}
        </button>
      </nav>
      <div class="fd-settings__panel">
        <section
          v-if="props.section === 'device'"
          class="fd-settings__content"
          data-state="settings-device"
        >
          <slot name="device" />
        </section>
        <section
          v-else-if="props.section === 'agent'"
          class="fd-settings__content"
          data-state="settings-agent"
        >
          <slot name="agent" />
        </section>
        <section
          v-else
          class="fd-settings__content fd-settings__placeholder"
          data-state="settings-library"
        >
          资源库将在下一阶段提供
        </section>
      </div>
    </div>
  </section>
</template>
