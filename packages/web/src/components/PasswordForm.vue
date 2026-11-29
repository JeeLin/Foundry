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
    class="fd-card"
    aria-labelledby="fd-password-title"
  >
    <h2
      id="fd-password-title"
      class="fd-card__title"
    >
      修改密码
    </h2>
    <form @submit.prevent="onSubmit">
      <div class="fd-field">
        <label
          class="fd-label"
          for="fd-current-password"
        >当前密码</label>
        <input
          id="fd-current-password"
          v-model="currentPassword"
          class="fd-input"
          type="password"
          name="current-password"
          autocomplete="current-password"
          required
        >
      </div>
      <div class="fd-field">
        <label
          class="fd-label"
          for="fd-new-password"
        >新密码</label>
        <input
          id="fd-new-password"
          v-model="newPassword"
          class="fd-input"
          type="password"
          name="new-password"
          autocomplete="new-password"
          required
        >
      </div>
      <button
        class="fd-button"
        type="submit"
      >
        保存新密码
      </button>
      <button
        class="fd-button fd-button--quiet"
        type="button"
        @click="emit('cancel')"
      >
        取消
      </button>
      <p
        v-if="error"
        class="fd-error"
        role="alert"
      >
        {{ error }}
      </p>
    </form>
  </section>
</template>
