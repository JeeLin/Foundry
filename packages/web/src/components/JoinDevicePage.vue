<script setup lang="ts">
import { computed, ref } from 'vue'
import { formatDeviceTime, type TokenView } from '../api'
import { LOADING_TEXT } from '../text'
import { copyText } from '../clipboard'

interface Props {
  tokens: TokenView[]
  loading: boolean
  error?: string
  retryable?: boolean
  /** One-time plaintext token from `POST /api/tokens`; rendered once in the join command while this page is mounted and cleared by the shell on leave/logout. */
  feedback?: string
  hubUrl: string
}

const props = withDefaults(defineProps<Props>(), {
  error: undefined,
  retryable: true,
  feedback: undefined,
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
const tokenPlaceholder = '<token>'
const hasOneTimeToken = computed(() => props.feedback !== undefined && props.feedback.length > 0)
const joinCommand = computed(
  () => `${CLI_BINARY} join --hub ${props.hubUrl} --token ${hasOneTimeToken.value ? props.feedback : tokenPlaceholder}`,
)
type InstallPlatform = 'unix' | 'windows'
const installPlatform = ref<InstallPlatform>('unix')
/** The page carries ws(s)://; installers need the corresponding http(s):// origin. */
const hubHttpUrl = computed(() =>
  props.hubUrl
    .trim()
    .replace(/\/$/, '')
    .replace(/\/ws$/, '')
    .replace(/^ws:\/\//, 'http://')
    .replace(/^wss:\/\//, 'https://'),
)
const unixInstallCommand = computed(
  () => `curl -fsSL "${hubHttpUrl.value}/install.sh" | bash -s -- --hub "${hubHttpUrl.value}"`,
)
const windowsInstallCommand = computed(
  () => `irm "${hubHttpUrl.value}/install.ps1" | iex; Install-Fdnode -Hub "${hubHttpUrl.value}" -Token ${hasOneTimeToken.value ? props.feedback : tokenPlaceholder}`,
)

const unixUninstallCommand = computed(
  () => `curl -fsSL "${hubHttpUrl.value}/uninstall.sh" | bash -s`,
)
const windowsUninstallCommand = computed(
  () => `irm "${hubHttpUrl.value}/uninstall.ps1" | iex; Uninstall-Fdnode`,
)
const uninstallCommand = computed(() =>
  installPlatform.value === 'windows' ? windowsUninstallCommand.value : unixUninstallCommand.value,
)
const installCommand = computed(() =>
  installPlatform.value === 'windows' ? windowsInstallCommand.value : unixInstallCommand.value,
)
const agentPrompt = computed(() => {
  // The prompt follows the selected platform; without a one-time token the
  // literal `<token>` placeholder must never be dressed up as a runnable
  // command, so the join step degrades to instructions only.
  if (!hasOneTimeToken.value) {
    // No-token prompts must not reuse installCommand: the Windows form
    // embeds `-Token <token>`, which the agent would run verbatim.
    const installStep = installPlatform.value === 'windows'
      ? `irm "${hubHttpUrl.value}/install.ps1" | iex`
      : unixInstallCommand.value
    const joinStep = installPlatform.value === 'windows'
      ? '（页面生成一次性令牌后，再执行页面上的 Windows 一键命令（install.ps1）；当前没有可直接执行的令牌）'
      : '（页面生成一次性令牌后，再执行 join；当前没有可直接执行的令牌）'
    return `请在当前设备执行以下命令完成 Foundry 接入：\n`
      + `1. ${installStep}\n`
      + `2. ${joinStep}\n`
      + `完成后只回报：设备 ID、是否在线、是否发现 agent。不要保存令牌。`
  }
  return `请在当前设备执行以下命令完成 Foundry 接入：\n`
    + `1. ${installCommand.value}\n`
    + `2. ${joinCommand.value}\n`
    + `完成后只回报：设备 ID、是否在线、是否发现 agent。不要保存令牌。`
})
function selectInstallPlatform(platform: InstallPlatform): void {
  installPlatform.value = platform
}
const unusedCount = computed(() => props.tokens.filter((token) => token.used_at === null).length)
const hasTokens = computed(() => props.tokens.length > 0)

async function copy(text: string, target: string): Promise<void> {
  const result = await copyText(text)
  if (result === 'clipboard' || result === 'fallback') {
    copyError.value = undefined
    copiedTarget.value = target
  } else {
    copyError.value = result === 'selected' ? '已选中，请按 Ctrl+C 复制' : '复制失败，请手动选中'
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
      <section class="fd-join__section">
        <div class="fd-join__section-head">
          <h3>一键安装 {{ CLI_BINARY }}</h3>
          <span class="fd-hint">复制命令到目标设备执行</span>
        </div>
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
            Unix / macOS
          </button>
          <button
            type="button"
            class="fd-button fd-button--quiet"
            :aria-pressed="installPlatform === 'windows'"
            data-install-platform-windows
            @click="selectInstallPlatform('windows')"
          >
            Windows
          </button>
        </div>
        <div class="fd-command fd-join__command">
          <code
            class="fd-command__code"
            data-join-install-command
          >{{ installCommand }}</code>
          <button
            type="button"
            class="fd-button fd-button--quiet fd-command__copy"
            data-join-copy-install
            @click="copy(installCommand, 'install')"
          >
            复制
          </button>
        </div>
        <p
          v-if="copiedTarget === 'install'"
          class="fd-hint"
          role="status"
          data-join-copied="install"
        >
          已复制
        </p>
      </section>

      <section class="fd-join__section">
        <div class="fd-join__section-head">
          <h3>第二步：生成一次性令牌并接入</h3>
          <button
            type="button"
            class="fd-button"
            data-join-generate
            @click="emit('create')"
          >
            + 生成令牌
          </button>
        </div>
        <p
          v-if="hasOneTimeToken"
          class="fd-status-line"
          role="status"
          data-join-token-generated
        >
          令牌已生成，只显示这一次：离开本页后明文不保留。
        </p>
        <div class="fd-command fd-join__command">
          <code
            class="fd-command__code"
            data-join-command
          >{{ joinCommand }}</code>
          <button
            type="button"
            class="fd-button fd-button--quiet fd-command__copy"
            data-join-copy-join
            @click="copy(joinCommand, 'join')"
          >
            复制
          </button>
        </div>
        <p
          v-if="copiedTarget === 'join'"
          class="fd-hint"
          role="status"
          data-join-copied="join"
        >
          已复制
        </p>
        <p class="fd-hint">
          令牌只用于首次准入；接入后设备靠自己的密钥运行。
        </p>
      </section>

      <section class="fd-join__section">
        <div class="fd-join__section-head">
          <h3>给 agent 用的一键提示词</h3>
          <span class="fd-hint">复制给已接入的 agent，让它代执行安装与准入</span>
        </div>
        <article class="fd-join__quick-card">
          <h4>Agent 提示词</h4>
          <pre
            class="fd-code"
            data-join-prompt
          >{{ agentPrompt }}</pre>
          <button
            type="button"
            class="fd-button fd-button--quiet"
            data-join-copy-prompt
            @click="copy(agentPrompt, 'prompt')"
          >
            一键复制提示词
          </button>
          <p
            v-if="copiedTarget === 'prompt'"
            class="fd-hint"
            role="status"
            data-join-copied="prompt"
          >
            已复制
          </p>
        </article>
      </section>

      <section class="fd-join__section">
        <div class="fd-join__section-head">
          <h3>卸载本机 fdnode</h3>
          <span class="fd-hint">复制命令到目标设备执行；只清本机文件，不删 Hub 设备记录（设备记录仍在页面上）</span>
        </div>
        <div class="fd-command fd-join__command">
          <code
            class="fd-command__code"
            data-join-uninstall-command
          >{{ uninstallCommand }}</code>
          <button
            type="button"
            class="fd-button fd-button--quiet fd-command__copy"
            data-join-copy-uninstall
            @click="copy(uninstallCommand, 'uninstall')"
          >
            复制
          </button>
        </div>
        <p
          v-if="copiedTarget === 'uninstall'"
          class="fd-hint"
          role="status"
          data-join-copied="uninstall"
        >
          已复制
        </p>
      </section>

      <p
        v-if="copyError"
        class="fd-error"
        role="alert"
        data-join-copy-error
      >
        {{ copyError }}
      </p>

      <div
        class="fd-join__tokens"
        data-join-tokens
      >
        <div class="fd-join__tokens-head">
          <h3>令牌记录</h3>
          <span class="fd-hint">只显示指纹与状态</span>
        </div>
        <div class="fd-join__toolbar">
          <span class="fd-hint">未使用的令牌 {{ unusedCount }} 个</span>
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
            <code class="fd-token-row__id">{{ token.token_id.replace(/-.*$/, '') }}</code>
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

<style scoped>
.fd-join__section {
  display: flex;
  flex-direction: column;
  gap: var(--fd-space-3);
  padding-top: var(--fd-space-4);
  border-top: 1px solid var(--fd-border);
}

.fd-join__section-head,
.fd-join__tokens-head {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  justify-content: space-between;
  gap: var(--fd-space-2);
}

.fd-join__section-head h3,
.fd-join__tokens-head h3 {
  margin: 0;
  font-size: var(--fd-font-lg);
  line-height: var(--fd-line-lg);
  font-weight: var(--fd-font-weight-strong);
}

.fd-join__quick-card {
  display: flex;
  flex-direction: column;
  gap: var(--fd-space-2);
  padding: var(--fd-space-3);
  background: var(--fd-surface-raised);
  border: 1px solid var(--fd-border);
  border-radius: var(--fd-radius);
}

.fd-join__quick-card h4 {
  margin: 0;
  font-size: var(--fd-font-sm);
  line-height: var(--fd-line-sm);
  font-weight: var(--fd-font-weight-strong);
}

.fd-join__quick-card pre {
  margin: 0;
  white-space: pre-wrap;
  word-break: break-word;
}

/* FD-09: .fd-command's global `flex: 1 1 32ch` reads the 32ch basis as a
   height inside this column flex section (~244px tall). Pin the basis to
   content height on this page only. */
.fd-join__command {
  flex: 0 0 auto;
}

.fd-join__platforms {
  display: flex;
  flex-wrap: wrap;
  gap: var(--fd-space-2);
}

@media (max-width: 720px) {
  .fd-join__platforms {
    flex-direction: column;
    align-items: stretch;
  }
}
</style>
