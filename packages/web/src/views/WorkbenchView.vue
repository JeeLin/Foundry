<script setup lang="ts">
import { computed } from 'vue'
import { injectApp } from '../app-context'

const { workbenchResource, workbenchAccess, workbenchAccessFailed, show } = injectApp()

const resource = computed(() => workbenchResource.value?.resource ?? null)
const environment = computed(() => workbenchResource.value?.environment ?? '')
const credentialLabel = computed(() => {
  if (workbenchAccessFailed.value) return '凭据状态读取失败'
  if (!workbenchAccess.value) return '检查凭据…'
  return workbenchAccess.value.fd_credential_ready ? '凭据已加载（仅 Hub 内部使用）' : '未设置凭据'
})
const accountLabel = computed(() => {
  if (workbenchAccessFailed.value) return '账户状态未知'
  const username = workbenchAccess.value?.fd_username ?? ''
  return username ? `账户 ${username}` : '账户未设置'
})
const pane = computed(() => {
  const kind = resource.value?.fd_kind ?? ''
  if (kind === 'SSH') return 'ssh'
  if (kind === 'S3') return 's3'
  return 'sql'
})
const title = computed(() => resource.value?.name ?? '')
const mode = computed(() => resource.value?.mode ?? '只读')
const address = computed(() => resource.value?.address ?? '')
const mcpLabel = computed(() => (resource.value?.mcp ? 'MCP：' + mode.value : '未作为 MCP 暴露'))
</script>

<template>
  <div class="view-inner" data-test="view-workbench">
    <div class="page-head">
      <button type="button" class="btn btn-ghost btn-sm" data-test="workbench-back" @click="show('resources')">← 资源 / MCP</button>
      <h1 data-test="workbench-title">{{ title }}</h1>
      <span class="chip accent" data-test="workbench-env">{{ environment }}</span>
      <span class="chip bad" data-test="workbench-mode">{{ mode }}</span>
      <span class="chip" data-test="workbench-visible">仅你可见</span>
      <span class="chip" data-test="workbench-account">{{ accountLabel }}</span>
      <span class="chip" data-test="workbench-credential">{{ credentialLabel }}</span>
      <span class="sp"></span>
      <span class="hint">直接打开 · 没有会话 · 不经 agent</span>
    </div>
    <div class="pad">
      <div v-if="pane === 'sql'" class="panel" data-test="workbench-pane-sql">
        <div class="tag-row"><span class="chip">环境 {{ environment }}</span><span class="chip">SQL · {{ address }}</span><span class="chip">{{ mcpLabel }}</span><span class="sp"></span><button type="button" class="btn btn-primary btn-sm">运行<span class="shortcut-hint"> ⌘↵</span></button></div>
        <div class="sql-editor">SELECT id, user_id, created_at FROM orders WHERE user_id = 1041 ORDER BY created_at DESC LIMIT 20;</div>
        <table class="tbl"><thead><tr><th>id</th><th>user_id</th><th>created_at</th></tr></thead><tbody><tr><td class="mono">88231</td><td class="mono">1041</td><td class="mono">2026-12-24 13:50</td></tr><tr><td class="mono">88104</td><td class="mono">1041</td><td class="mono">2026-12-24 11:22</td></tr></tbody></table>
        <p class="hint">只读模式：执行层拒绝写 SQL 与多语句。（mock）</p>
      </div>
      <div v-else-if="pane === 'ssh'" class="panel" data-test="workbench-pane-ssh">
        <div class="tag-row"><span class="chip">环境 {{ environment }}</span><span class="chip">SSH · {{ address }}</span><span class="chip">{{ mcpLabel }}</span><span class="sp"></span><button type="button" class="btn btn-sm">重新连接</button><button type="button" class="btn btn-ghost btn-sm">断开</button></div>
        <div class="term">
          opencode@devbox:~/Foundry$ bun run test
          running 148 tests...
          ok 148 passed
        </div>
        <p class="hint">这是你自己的终端会话；agent 看不到它，除非资源按会话授权。</p>
      </div>
      <div v-else class="panel" data-test="workbench-pane-s3">
        <div class="tag-row"><span class="chip">环境 {{ environment }}</span><span class="chip">S3 · {{ address }}</span><span class="sp"></span></div>
        <table class="tbl"><thead><tr><th>对象</th><th>大小</th><th>修改时间</th></tr></thead><tbody><tr><td class="mono">notes/2026-12-24.md</td><td class="mono">4.2 KB</td><td class="mono">2026-12-24 09:10</td></tr><tr><td class="mono">dumps/backup-1219.sql.gz</td><td class="mono">118 MB</td><td class="mono">2026-12-19 02:00</td></tr></tbody></table>
        <p class="hint">只读桶：上传 / 删除不可用。手动打开的资源只对你可见。</p>
      </div>
      <p class="hint">手动打开的资源只对你可见，不会成为 agent 的工具；要让 agent 用，在会话里授权。</p>
    </div>
  </div>
</template>
