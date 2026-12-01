<script setup lang="ts">
/* global navigator */
import { computed, ref } from 'vue'
import { formatDeviceTime, type TokenView } from '../api'

const props = withDefaults(
  defineProps<{
    tokens: TokenView[]
    loading: boolean
    error?: string
    retryable?: boolean
    /** One-time plaintext token from `POST /api/tokens`; absent means placeholder. */
    feedback?: string
    hubUrl: string
  }>(),
  { error: undefined, retryable: true, feedback: undefined },
)

const emit = defineEmits<{
  create: []
  revoke: [tokenId: string]
  retry: []
}>()

const copyError = ref<string | undefined>(undefined)
const cliCommand = 'fdcli'
const joinCommand = computed(() => `fdcli join --hub ${props.hubUrl} --token ${props.feedback ?? '<token>'}`)
const unusedCount = computed(() => props.tokens.filter((token) => token.used_at === null).length)
const hasTokens = computed(() => props.tokens.length > 0)

async function copy(text: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(text)
    copyError.value = undefined
  } catch {
    copyError.value = '复制失败，请手动选中'
  }
}
</script>

<template>
  <section
    class="fd-banner"
    aria-labelledby="fd-access-title"
    data-testid="access-panel"
  >
    <h3
      id="fd-access-title"
      class="fd-banner__title"
    >
      接入一台设备
    </h3>

    <div
      v-if="error"
      class="fd-error-block"
      data-testid="access-error"
    >
      <p
        class="fd-error"
        role="alert"
      >
        {{ error }}
      </p>
      <button
        v-if="retryable"
        type="button"
        class="fd-button fd-button--quiet"
        data-testid="access-retry"
        @click="emit('retry')"
      >
        重试
      </button>
      <button
        v-else
        type="button"
        class="fd-button fd-button--quiet"
        data-testid="access-dismiss-error"
        @click="emit('retry')"
      >
        返回
      </button>
    </div>

    <p
      v-else-if="loading"
      class="fd-hint"
      data-testid="access-loading"
    >
      加载中…
    </p>

    <template v-else>
      <p
        v-if="feedback"
        class="fd-status-line"
        role="status"
        data-testid="token-generated"
      >
        令牌已生成，只显示这一次
      </p>

      <div class="fd-banner__body">
        <div class="fd-banner__line">
          <span class="fd-hint">1) 在这台设备上执行（令牌只显示一次）：</span>
          <div class="fd-command">
            <code
              class="fd-command__code"
              data-testid="join-command"
            >{{ joinCommand }}</code>
            <button
              type="button"
              class="fd-button fd-button--quiet fd-command__copy"
              data-testid="copy-join"
              @click="copy(joinCommand)"
            >
              复制
            </button>
          </div>
        </div>
        <div class="fd-banner__line">
          <span class="fd-hint">2) 之后直接运行：</span>
          <div class="fd-command">
            <code
              class="fd-command__code"
              data-testid="cli-command"
            >{{ cliCommand }}</code>
            <button
              type="button"
              class="fd-button fd-button--quiet fd-command__copy"
              data-testid="copy-cli"
              @click="copy(cliCommand)"
            >
              复制
            </button>
          </div>
        </div>
        <p
          v-if="copyError"
          class="fd-error"
          role="alert"
          data-testid="copy-error"
        >
          {{ copyError }}
        </p>
      </div>

      <div class="fd-token-toolbar">
        <span class="fd-hint">令牌：&lt;未使用 {{ unusedCount }} 个&gt;</span>
        <button
          type="button"
          class="fd-button"
          data-testid="generate-token"
          @click="emit('create')"
        >
          生成令牌
        </button>
      </div>

      <div
        v-if="hasTokens"
        class="fd-token-list"
      >
        <div
          v-for="token in tokens"
          :key="token.token_id"
          class="fd-token-row"
          data-testid="token-row"
        >
          <code class="fd-token-row__id">{{ token.token_id.slice(0, 8) }}</code>
          <span class="fd-token-row__time">创建 {{ formatDeviceTime(token.created_at) }}</span>
          <button
            type="button"
            class="fd-button fd-button--quiet"
            data-testid="token-revoke"
            @click="emit('revoke', token.token_id)"
          >
            撤销
          </button>
        </div>
      </div>
      <p
        v-else
        class="fd-empty"
        data-testid="access-empty"
      >
        还没有令牌。点击「生成令牌」创建第一枚。
      </p>
    </template>
  </section>
</template>
