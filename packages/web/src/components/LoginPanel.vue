<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { LOGIN_HINT, SETUP_TOKEN_HINT } from '../api'

/** Auth surface the panel can open on; `setup` is the first-run form only. */
export type AuthMode = 'login' | 'setup'

const props = withDefaults(
  defineProps<{
    /** Mode the panel opens in; `setup` makes the first-run entry visible on mount. */
    initialMode?: AuthMode
    error?: string
  }>(),
  { initialMode: 'login', error: undefined },
)

const emit = defineEmits<{
  submit: [password: string]
  setup: [token: string, password: string]
}>()

/** Form ids the tabs point at with `aria-controls`; one form exists at a time. */
const LOGIN_FORM_ID = 'af-login-form'
const SETUP_FORM_ID = 'af-setup-form'

/** Tab the panel shows; `initialMode` supplies the `login` default. */
const mode = ref<AuthMode>(props.initialMode)
// The Hub answers `/api/me` asynchronously, so a probe that settles after mount
// must still pick the right form instead of freezing the pre-probe default.
watch(() => props.initialMode, (next) => {
  mode.value = next
})

const password = ref('')
const setupToken = ref('')
const setupPassword = ref('')

const isSetup = computed(() => mode.value === 'setup')
const title = computed(() => (isSetup.value ? '首次设置 AgentFleet' : '登录 AgentFleet'))
/** First-run hint for a fresh hub, login hint for a configured one. */
const notice = computed(() => {
  if (props.error) {
    return undefined
  }
  return isSetup.value ? SETUP_TOKEN_HINT : LOGIN_HINT
})

function switchMode(next: AuthMode) {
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
        :aria-controls="LOGIN_FORM_ID"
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
        :aria-controls="SETUP_FORM_ID"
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
      :id="SETUP_FORM_ID"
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
      :id="LOGIN_FORM_ID"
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
