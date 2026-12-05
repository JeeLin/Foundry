<script setup lang="ts">
import { computed, ref } from 'vue'
import { formatDeviceTime, type TokenView } from '../api'
import { LOADING_TEXT } from '../text'

interface Props {
  tokens: TokenView[]
  loading: boolean
  error?: string
  retryable?: boolean
  /** One-time plaintext token from `POST /api/tokens`; absent means no token on screen. */
  feedback?: string
  hubUrl: string
  /** The same Hub warning the shell shows: this page is where it matters most. */
  externalAccess?: boolean
}

const props = withDefaults(defineProps<Props>(), {
  error: undefined,
  retryable: true,
  feedback: undefined,
  externalAccess: false,
})

const emit = defineEmits<{
  create: []
  revoke: [tokenId: string]
  retry: []
  /** Leaving a non-retryable error is navigation, not a retry of the failed read. */
  dismiss: []
}>()

const copyError = ref<string | undefined>(undefined)
const copiedTarget = ref<string | undefined>(undefined)
/** The row awaiting a second click; revocation is destructive, so it asks. */
const pendingRevoke = ref<string | undefined>(undefined)

const CLI_BINARY = 'fdnode'
const cliCommand = CLI_BINARY
const joinCommand = computed(
  () => `${CLI_BINARY} join --hub ${props.hubUrl} --token ${props.feedback ?? '<token>'}`,
)
type InstallPlatform = 'unix' | 'windows'
const installPlatform = ref<InstallPlatform>('unix')
/** The page carries ws(s)://; installers need the corresponding http(s):// origin. */
const hubHttpUrl = computed(() =>
  props.hubUrl
    .replace(/\/$/, '')
    .replace(/^ws:\/\//, 'http://')
    .replace(/^wss:\/\//, 'https://'),
)
const installCommand = computed(() => {
  const token = props.feedback ?? '<token>'
  if (installPlatform.value === 'windows') {
    return `irm "${hubHttpUrl.value}/install.ps1" | iex; Install-Fdnode -Hub "${hubHttpUrl.value}" -Token "${token}"`
  }
  return `curl -fsSL "${hubHttpUrl.value}/install.sh" | bash -s -- --hub "${hubHttpUrl.value}" --token "${token}"`
})
function selectInstallPlatform(platform: InstallPlatform): void {
  installPlatform.value = platform
}
const unusedCount = computed(() => props.tokens.filter((token) => token.used_at === null).length)
const hasTokens = computed(() => props.tokens.length > 0)

async function copy(text: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(text)
    copyError.value = undefined
    copiedTarget.value = text
  } catch {
    copyError.value = '复制失败，请手动选中'
    copiedTarget.value = undefined
  }
}

function askRevoke(tokenId: string): void {
  pendingRevoke.value = tokenId
}

function cancelRevoke(): void {
  pendingRevoke.value = undefined
}

function confirmRevoke(tokenId: string): void {
  pendingRevoke.value = undefined
  emit('revoke', tokenId)
}
</script>

<template>
  <section
    class="fd-page fd-page--join"
    data-page="join-device"
    aria-labelledby="fd-join-title"
  >
    <header class="fd-page__header">
      <h2
        id="fd-join-title"
        class="fd-page__title"
      >
        接入一台设备
      </h2>
      <p class="fd-page__description">
        在设备上装一次 <code class="fd-code">{{ CLI_BINARY }}</code>，用一次性令牌完成首次准入；之后靠设备自己的密钥。
      </p>
    </header>

    <div
      v-if="props.error"
      class="fd-error-block"
      data-join-error
    >
      <p
        class="fd-error"
        role="alert"
      >
        {{ props.error }}
      </p>
      <button
        v-if="props.retryable"
        type="button"
        class="fd-button fd-button--quiet"
        data-join-retry
        @click="emit('retry')"
      >
        重试
      </button>
      <button
        v-else
        type="button"
        class="fd-button fd-button--quiet"
        data-join-dismiss-error
        @click="emit('dismiss')"
      >
        返回
      </button>
    </div>

    <p
      v-else-if="props.loading"
      class="fd-hint"
      data-join-loading
    >
      {{ LOADING_TEXT }}
    </p>

    <template v-else>
      <p
        v-if="props.feedback"
        class="fd-status-line"
        role="status"
        data-join-token-generated
      >
        令牌已生成，只显示这一次：离开本页后明文不保留
      </p>

      <ol class="fd-join__steps">
        <li class="fd-join__step">
          <p class="fd-join__step-label">
            第一步：在这台设备上执行
          </p>
          <div class="fd-command">
            <code
              class="fd-command__code"
              data-join-command
            >{{ joinCommand }}</code>
            <button
              type="button"
              class="fd-button fd-button--quiet fd-command__copy"
              data-join-copy-join
              @click="copy(joinCommand)"
            >
              复制
            </button>
          </div>
          <p
            v-if="copiedTarget === joinCommand"
            class="fd-hint"
            role="status"
            data-join-copied="join"
          >
            已复制
          </p>
        </li>

        <li class="fd-join__step">
          <p class="fd-join__step-label">
            第二步：之后直接启动
          </p>
          <div class="fd-command">
            <code
              class="fd-command__code"
              data-join-cli
            >{{ cliCommand }}</code>
            <button
              type="button"
              class="fd-button fd-button--quiet fd-command__copy"
              data-join-copy-cli
              @click="copy(cliCommand)"
            >
              复制
            </button>
          </div>
          <p
            v-if="copiedTarget === cliCommand"
            class="fd-hint"
            role="status"
            data-join-copied="cli"
          >
            已复制
          </p>
        </li>

        <li class="fd-join__step">
          <p class="fd-join__step-label">
            第三步：一键安装（可选，含下载校验与服务注册）
          </p>
          <div
            class="fd-join__platforms"
            role="group"
            aria-label="一键安装平台"
          >
            <button
              type="button"
              class="fd-button fd-button--quiet"
              :aria-pressed="installPlatform === 'unix'"
              data-install-platform-unix
              @click="selectInstallPlatform('unix')"
            >
              Linux / macOS
            </button>
            <button
              type="button"
              class="fd-button fd-button--quiet"
              :aria-pressed="installPlatform === 'windows'"
              data-install-platform-windows
              @click="selectInstallPlatform('windows')"
            >
              Windows PowerShell
            </button>
          </div>
          <div class="fd-command">
            <code
              class="fd-command__code"
              data-join-install-command
            >{{ installCommand }}</code>
            <button
              type="button"
              class="fd-button fd-button--quiet fd-command__copy"
              data-join-copy-install
              @click="copy(installCommand)"
            >
              复制
            </button>
          </div>
          <p
            v-if="copiedTarget === installCommand"
            class="fd-hint"
            role="status"
            data-join-copied="install"
          >
            已复制
          </p>
        </li>
      </ol>

      <p
        v-if="copyError"
        class="fd-error"
        role="alert"
        data-join-copy-error
      >
        {{ copyError }}
      </p>

      <p class="fd-hint">
        设备密钥在设备本地生成，Hub 只存指纹；令牌只用于首次准入，接入后可随时撤销。
      </p>

      <div
        class="fd-join__tokens"
        data-join-tokens
      >
        <section
          v-if="props.externalAccess"
          class="fd-banner fd-banner--danger"
          role="alert"
          data-join-external-warning
        >
          Hub 不在回环地址上，请确认前面有 HTTPS 反向代理；否则令牌会以明文经过网络。
        </section>

        <div class="fd-join__toolbar">
          <span class="fd-hint">未使用的令牌 {{ unusedCount }} 个</span>
          <button
            type="button"
            class="fd-button"
            data-join-generate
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
            v-for="token in props.tokens"
            :key="token.token_id"
            class="fd-token-row"
            data-join-token-row
          >
            <code class="fd-token-row__id">{{ token.token_id.slice(0, 8) }}</code>
            <span class="fd-token-row__time">创建 {{ formatDeviceTime(token.created_at) }}</span>
            <span
              v-if="token.used_at !== null"
              class="fd-hint"
            >已使用</span>
            <template v-if="pendingRevoke === token.token_id">
              <span class="fd-hint">撤销后该令牌立刻失效，确定？</span>
              <button
                type="button"
                class="fd-button fd-button--danger"
                data-join-revoke-confirm
                @click="confirmRevoke(token.token_id)"
              >
                确定撤销
              </button>
              <button
                type="button"
                class="fd-button fd-button--quiet"
                data-join-revoke-cancel
                @click="cancelRevoke"
              >
                取消
              </button>
            </template>
            <button
              v-else
              type="button"
              class="fd-button fd-button--quiet"
              data-join-revoke
              @click="askRevoke(token.token_id)"
            >
              撤销
            </button>
          </div>
        </div>
        <p
          v-else
          class="fd-empty"
          data-join-empty
        >
          还没有令牌。点击「生成令牌」创建第一枚。
        </p>
      </div>
    </template>
  </section>
</template>
