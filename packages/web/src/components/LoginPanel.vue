<script setup lang="ts">
import { computed, ref } from 'vue'
import { SETUP_TOKEN_HINT } from '../api'

type Mode = 'login' | 'setup'

const props = defineProps<{
  /** Mode the panel opens in; `setup` makes the first-run entry visible on mount. */
  initialMode?: Mode
  error?: string
}>()

const emit = defineEmits<{
  submit: [password: string]
  setup: [token: string, password: string]
}>()

const mode = ref<Mode>(props.initialMode ?? 'login')
const password = ref('')
const setupToken = ref('')
const setupPassword = ref('')

const isSetup = computed(() => mode.value === 'setup')
const title = computed(() => (isSetup.value ? '首次设置 AgentFleet' : '登录 AgentFleet'))
const notice = computed(() => {
  if (props.error) {
    return undefined
  }
  return isSetup.value ? SETUP_TOKEN_HINT : undefined
})

function switchMode(next: Mode) {
  if (next === mode.value) {
    return
  }
  mode.value = next
  password.value = ''
  setupToken.value = ''
  setupPassword.value = ''
}

function onSubmit() {
  emit('submit', password.value)
}

function onSetupSubmit() {
  emit('setup', setupToken.value, setupPassword.value)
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
      {{ title }}
    </h2>
    <div
      class="af-tabs"
      role="tablist"
      aria-label="认证方式"
    >
      <button
        id="af-login-tab"
        class="af-tab"
        type="button"
        role="tab"
        :aria-selected="!isSetup"
        @click="switchMode('login')"
      >
        登录
      </button>
      <button
        id="af-setup-tab"
        class="af-tab"
        type="button"
        role="tab"
        :aria-selected="isSetup"
        @click="switchMode('setup')"
      >
        首次设置
      </button>
    </div>

    <p
      v-if="notice"
      class="af-hint"
    >
      {{ notice }}
    </p>

    <form
      v-if="isSetup"
      @submit.prevent="onSetupSubmit"
    >
      <div class="af-field">
        <label
          class="af-label"
          for="af-setup-token"
        >Setup token</label>
        <input
          id="af-setup-token"
          v-model="setupToken"
          class="af-input"
          type="text"
          name="token"
          autocomplete="off"
          required
        >
      </div>
      <div class="af-field">
        <label
          class="af-label"
          for="af-setup-password"
        >新密码</label>
        <input
          id="af-setup-password"
          v-model="setupPassword"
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
        首次设置
      </button>
    </form>
    <form
      v-else
      @submit.prevent="onSubmit"
    >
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
