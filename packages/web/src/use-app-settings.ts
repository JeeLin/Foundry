import { ref } from 'vue'

export const SETTINGS_SECTIONS = [
  { key: 'device', label: '设备' },
  { key: 'agent', label: 'agent' },
  { key: 'library', label: '资源库' },
] as const

export type SettingsSection = (typeof SETTINGS_SECTIONS)[number]['key']

export function useAppSettings() {
  const section = ref<SettingsSection>('device')
  const view = ref<'panel' | 'join'>('panel')

  function openSection(next: SettingsSection): void {
    section.value = next
    if (next === 'device') {
      view.value = 'panel'
    }
  }

  function openJoin(): void {
    section.value = 'device'
    view.value = 'join'
  }

  function backToDevices(): void {
    section.value = 'device'
    view.value = 'panel'
  }

  return { section, view, openSection, openJoin, backToDevices }
}
