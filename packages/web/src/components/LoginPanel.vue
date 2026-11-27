<script setup lang="ts">
import { ref } from 'vue'

defineProps<{
  error?: string
}>()

const emit = defineEmits<{
  submit: [password: string]
}>()

const password = ref('')

function onSubmit() {
  emit('submit', password.value)
}
</script>

<template>
  <section
    class="af-card af-card--login"
    aria-labelledby="af-login-title"
  >
    <h2
      id="af-login-title"
      class="af-card__title"
    >
      登录 AgentFleet
    </h2>
    <form @submit.prevent="onSubmit">
      <div class="af-field">
        <label
          class="af-label"
          for="af-password"
        >密码</label>
        <input
          id="af-password"
          v-model="password"
          class="af-input"
          type="password"
          name="password"
          autocomplete="current-password"
          required
        >
      </div>
      <button
        class="af-button"
        type="submit"
      >
        登录
      </button>
    </form>
    <p
      v-if="error"
      class="af-error"
      role="alert"
    >
      {{ error }}
    </p>
  </section>
</template>
