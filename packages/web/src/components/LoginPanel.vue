<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { LOGIN_HINT, SETUP_TOKEN_FILE_HINT, SETUP_TOKEN_HINT } from '../api'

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
const LOGIN_FORM_ID = 'fd-login-form'
const SETUP_FORM_ID = 'fd-setup-form'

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
const showPassword = ref(false)
const showSetupPassword = ref(false)

const isSetup = computed(() => mode.value === 'setup')
const title = computed(() => (isSetup.value ? '首次设置' : '登录'))
const passwordInputType = computed(() => (showPassword.value ? 'text' : 'password'))
const setupPasswordInputType = computed(() => (showSetupPassword.value ? 'text' : 'password'))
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

function togglePassword() {
  showPassword.value = !showPassword.value
}

function toggleSetupPassword() {
  showSetupPassword.value = !showSetupPassword.value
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
    class="fd-card fd-card--login"
    aria-labelledby="fd-login-title"
  >
    <div class="fd-card__brand">
      <h2
        id="fd-login-title"
        class="fd-card__title"
      >
        {{ title }}
      </h2>
    </div>
    <div
      class="fd-tabs"
      role="tablist"
      aria-label="认证方式"
    >
      <button
        id="fd-login-tab"
        class="fd-tab"
        type="button"
        role="tab"
        :aria-selected="!isSetup"
        :aria-controls="LOGIN_FORM_ID"
        @click="switchMode('login')"
      >
        登录
      </button>
      <button
        id="fd-setup-tab"
        class="fd-tab"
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
      class="fd-hint"
    >
      {{ notice }}
    </p>
    <p
      v-if="isSetup"
      class="fd-hint"
      data-testid="setup-token-file-hint"
    >
      {{ SETUP_TOKEN_FILE_HINT }}
    </p>

    <form
      v-if="isSetup"
      :id="SETUP_FORM_ID"
      @submit.prevent="onSetupSubmit"
    >
      <p class="fd-setup-guide">
        token 来源：Hub 日志中的 “hub: initial setup token” 或数据目录 setup-token.txt（权限 0600）；设置密码成功后该文件立即删除。
      </p>
      <div class="fd-field">
        <label
          class="fd-label"
          for="fd-setup-token"
        >Setup token</label>
        <input
          id="fd-setup-token"
          v-model="setupToken"
          class="fd-input"
          type="text"
          name="token"
          autocomplete="off"
          required
        >
      </div>
      <div class="fd-field">
        <label
          class="fd-label"
          for="fd-setup-password"
        >新密码</label>
        <div class="fd-password-field">
          <input
            id="fd-setup-password"
            v-model="setupPassword"
            class="fd-input fd-input--with-toggle"
            :type="setupPasswordInputType"
            name="new-password"
            autocomplete="new-password"
            required
          >
          <button
            class="fd-password-toggle"
            type="button"
            :aria-label="showSetupPassword ? '隐藏密码' : '显示密码'"
            :aria-pressed="showSetupPassword"
            @click="toggleSetupPassword"
          >
            <svg
              viewBox="0 0 24 24"
              aria-hidden="true"
              focusable="false"
            >
              <path d="M2 12s3.6-6 10-6 10 6 10 6-3.6 6-10 6-10-6-10-6Z" />
              <circle
                cx="12"
                cy="12"
                r="3"
              />
            </svg>
          </button>
        </div>
      </div>
      <button
        class="fd-button"
        type="submit"
      >
        首次设置
      </button>
      <p class="fd-submit-hint">
        按 Enter 提交
      </p>
    </form>
    <form
      v-else
      :id="LOGIN_FORM_ID"
      @submit.prevent="onSubmit"
    >
      <div class="fd-field">
        <label
          class="fd-label"
          for="fd-password"
        >密码</label>
        <div class="fd-password-field">
          <input
            id="fd-password"
            v-model="password"
            class="fd-input fd-input--with-toggle"
            :type="passwordInputType"
            name="password"
            autocomplete="current-password"
            required
          >
          <button
            class="fd-password-toggle"
            type="button"
            :aria-label="showPassword ? '隐藏密码' : '显示密码'"
            :aria-pressed="showPassword"
            @click="togglePassword"
          >
            <svg
              viewBox="0 0 24 24"
              aria-hidden="true"
              focusable="false"
            >
              <path d="M2 12s3.6-6 10-6 10 6 10 6-3.6 6-10 6-10-6-10-6Z" />
              <circle
                cx="12"
                cy="12"
                r="3"
              />
            </svg>
          </button>
        </div>
      </div>
      <button
        class="fd-button"
        type="submit"
      >
        登录
      </button>
      <p class="fd-submit-hint">
        按 Enter 提交
      </p>
    </form>
    <p
      v-if="error"
      class="fd-error"
      role="alert"
    >
      {{ error }}
    </p>
  </section>
</template>
