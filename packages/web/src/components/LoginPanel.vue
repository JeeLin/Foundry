<script lang="ts">
export type AuthMode = 'login' | 'setup'
</script>

<script setup lang="ts">
import { computed, defineComponent, h, ref, watch } from 'vue'
import { LOGIN_HINT, SETUP_TOKEN_FILE_HINT, SETUP_TOKEN_HINT } from '../api'
import PasswordToggle from './PasswordToggle.vue'

/**
 * The fixed-height error slot shared by both auth cards (login / setup).
 * Both cards are mutually exclusive branches, so one definition renders
 * whichever card is active; extraction keeps the `login-error` alert markup
 * (and its slot styling) in exactly one place.
 */
const AuthErrorSlot = defineComponent({
  name: 'AuthErrorSlot',
  props: {
    error: { type: String, default: undefined },
  },
  setup(props) {
    return () =>
      h('div', { 'class': 'fd-auth-card__error-slot', 'data-auth-error-slot': '' }, [
        props.error
          ? h('p', { 'class': 'fd-error', 'role': 'alert', 'data-auth-error': '', 'data-testid': 'login-error' }, props.error)
          : null,
      ])
  },
})

const props = withDefaults(
  defineProps<{
    /** Server-probed init state: uninitialized shows setup only, initialized shows login only. */
    initialMode?: AuthMode
    error?: string
  }>(),
  { initialMode: 'login', error: undefined },
)

const emit = defineEmits<{
  submit: [password: string]
  setup: [token: string, password: string]
}>()

const LOGIN_FORM_ID = 'fd-login-form'
const SETUP_FORM_ID = 'fd-setup-form'

const activeMode = computed(() => props.initialMode)
const password = ref('')
const setupToken = ref('')
const setupPassword = ref('')
const showPassword = ref(false)
const showSetupPassword = ref(false)
const submitting = ref(false)

// A failed attempt comes back as the `error` prop; clearing the busy flag
// then makes the form retryable. A successful attempt unmounts the panel.
watch(
  () => props.error,
  (error) => {
    if (error) {
      submitting.value = false
    }
  },
)
const passwordInputType = computed(() => (showPassword.value ? 'text' : 'password'))
const setupPasswordInputType = computed(() => (showSetupPassword.value ? 'text' : 'password'))

function togglePassword() {
  showPassword.value = !showPassword.value
}

function toggleSetupPassword() {
  showSetupPassword.value = !showSetupPassword.value
}

function onSubmit() {
  if (submitting.value) {
    return
  }
  submitting.value = true
  emit('submit', password.value)
}

function onSetupSubmit() {
  if (submitting.value) {
    return
  }
  submitting.value = true
  emit('setup', setupToken.value, setupPassword.value)
}
</script>

<template>
  <section
    class="fd-auth-grid"
    data-auth-grid
    :data-active-mode="activeMode"
    :aria-label="activeMode === 'login' ? 'Foundry 登录' : 'Foundry 首次设置'"
  >
    <template v-if="activeMode === 'login'">
      <article
        class="fd-card fd-card--login fd-auth-card"
        data-card="login"
        :data-active="'true'"
        aria-labelledby="fd-login-title"
      >
        <div class="fd-card__brand">
          <h2
            id="fd-login-title"
            class="fd-card__title"
          >
            登录
          </h2>
        </div>
        <AuthErrorSlot :error="props.error" />
        <p class="fd-hint">
          {{ LOGIN_HINT }}
        </p>

        <form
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
              <PasswordToggle
                :visible="showPassword"
                @toggle="togglePassword"
              />
            </div>
          </div>
          <button
            class="fd-button"
            type="submit"
            data-testid="login-submit"
            :disabled="submitting"
            :aria-busy="submitting ? 'true' : undefined"
          >
            {{ submitting ? '登录中…' : '登录' }}
          </button>
        </form>
      </article>
    </template>

    <template v-else>
      <article
        class="fd-card fd-card--login fd-auth-card"
        data-card="setup"
        :data-active="'true'"
        aria-labelledby="fd-setup-title"
      >
        <div class="fd-card__brand">
          <h2
            id="fd-setup-title"
            class="fd-card__title"
          >
            首次设置
          </h2>
        </div>
        <AuthErrorSlot :error="props.error" />
        <p class="fd-auth-card__intro">
          用服务端生成的 setup token 创建密码。
        </p>
        <p class="fd-hint">
          {{ SETUP_TOKEN_HINT }}
        </p>
        <p
          class="fd-hint"
          data-testid="setup-token-file-hint"
        >
          {{ SETUP_TOKEN_FILE_HINT }}
        </p>

        <form
          :id="SETUP_FORM_ID"
          @submit.prevent="onSetupSubmit"
        >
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
              <PasswordToggle
                :visible="showSetupPassword"
                @toggle="toggleSetupPassword"
              />
            </div>
          </div>
          <button
            class="fd-button"
            type="submit"
            data-testid="setup-submit"
            :disabled="submitting"
            :aria-busy="submitting ? 'true' : undefined"
          >
            {{ submitting ? '提交中…' : '进入 Foundry' }}
          </button>
        </form>
      </article>
    </template>
  </section>
</template>

<style scoped>
.fd-auth-grid {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  justify-items: center;
  gap: var(--fd-space-4);
  align-items: start;
}

.fd-auth-grid .fd-card--login {
  width: 100%;
  max-width: 32rem;
  margin-inline: 0;
}

.fd-auth-card {
  display: flex;
  flex-direction: column;
  gap: var(--fd-space-3);
}

.fd-auth-card .fd-card__brand {
  margin-bottom: 0;
  padding-bottom: var(--fd-space-3);
  border-bottom: 1px solid var(--fd-border);
}

.fd-auth-card__intro {
  margin: 0;
  color: var(--fd-text-muted);
  font-size: var(--fd-font-sm);
  line-height: var(--fd-line-sm);
}

/* Fixed error slot: always reserving one alert line (text line + alert
   padding + border) keeps the card top and every field below it in place
   when an error appears; longer messages wrap inside the slot and grow
   the card downward from its fixed top instead of pushing it down. */
.fd-auth-card__error-slot {
  min-height: calc(var(--fd-line-sm) + var(--fd-space-3) + var(--fd-space-3) + var(--fd-border-width) + var(--fd-border-width));
}

.fd-auth-card__error-slot :deep(.fd-error) {
  margin: 0;
}

.fd-auth-card form {
  display: flex;
  flex-direction: column;
  gap: var(--fd-space-3);
}

.fd-auth-card .fd-submit-hint {
  margin: calc(-1 * var(--fd-space-2)) 0 0;
  text-align: center;
}
</style>
