<script setup lang="ts">
import { ref } from 'vue'

defineProps<{
  error?: string
}>()

const emit = defineEmits<{
  submit: [currentPassword: string, newPassword: string]
  cancel: []
}>()

const currentPassword = ref('')
const newPassword = ref('')

function onSubmit() {
  emit('submit', currentPassword.value, newPassword.value)
}
</script>

<template>
  <section
    class="af-card"
    aria-labelledby="af-password-title"
  >
    <h2
      id="af-password-title"
      class="af-card__title"
    >
      修改密码
    </h2>
    <form @submit.prevent="onSubmit">
      <div class="af-field">
        <label
          class="af-label"
          for="af-current-password"
        >当前密码</label>
        <input
          id="af-current-password"
          v-model="currentPassword"
          class="af-input"
          type="password"
          name="current-password"
          autocomplete="current-password"
          required
        >
      </div>
      <div class="af-field">
        <label
          class="af-label"
          for="af-new-password"
        >新密码</label>
        <input
          id="af-new-password"
          v-model="newPassword"
          class="af-input"
          type="password"
          name="new-password"
          autocomplete="new-password"
          required
        >
      </div>
      <button
        class="af-button"
        type="submit"
      >
        保存新密码
      </button>
      <button
        class="af-button af-button--quiet"
        type="button"
        @click="emit('cancel')"
      >
        取消
      </button>
      <p
        v-if="error"
        class="af-error"
        role="alert"
      >
        {{ error }}
      </p>
    </form>
  </section>
</template>
