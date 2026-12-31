<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from 'vue'
import {
  closeWorkbenchChannel,
  openWorkbenchChannel,
  workbenchRedisGet,
  workbenchRedisKeys,
  workbenchS3DownloadUrl,
  workbenchS3Objects,
  workbenchSftpDownload,
  workbenchSftpList,
  workbenchSftpUpload,
  workbenchSqlQuery,
  workbenchSshWsUrl,
  type Resource,
  type ResourceConfig,
  type SqlQueryResult,
  type WorkbenchObject,
  type WorkbenchRedisValue,
} from '../api'
import { errorMessage } from '../errors'
import { formatTimestamp } from '../model'
import { createTerminal, type TerminalController } from '../terminal'
import CodeEditor from './CodeEditor.vue'

const props = withDefaults(defineProps<{
  environment: string
  resource: Resource
  sessionId?: string
  nodes?: string[]
  embedded?: boolean
}>(), { sessionId: '', nodes: () => [], embedded: false })

const kind = computed(() => props.resource.fd_kind)
const config = computed<ResourceConfig>(() => props.resource.fd_config ?? {})
const dialect = computed(() => String(config.value.dialect ?? 'auto'))
const boundNode = computed(() => props.resource.fd_node ?? '')

const selectedNode = ref('')
const channelId = ref('')
const activeNode = ref('')
const activeNodeLabel = computed(() => (activeNode.value === 'hub' ? 'Hub 本地' : activeNode.value || '未连接'))
const connecting = ref(false)
const ready = ref(false)
const connectError = ref('')

const sql = ref('SELECT 1')
const sqlResult = ref<SqlQueryResult | null>(null)
const sqlError = ref('')
const sqlBusy = ref(false)

const s3Prefix = ref('')
const s3Objects = ref<WorkbenchObject[]>([])
const s3NextToken = ref('')
const s3Error = ref('')
const s3Busy = ref(false)

const sftpPath = ref('/')
const sftpObjects = ref<WorkbenchObject[]>([])
const sftpError = ref('')
const sftpBusy = ref(false)
const sftpPreview = ref<{ path: string; content: string; language: 'sql' | 'text' } | null>(null)
const SFTP_PREVIEW_LIMIT = 512 * 1024

const redisPattern = ref('*')
const redisKeys = ref<string[]>([])
const redisValue = ref<WorkbenchRedisValue | null>(null)
const redisError = ref('')
const redisBusy = ref(false)

const termEl = ref<HTMLElement | null>(null)
const term = ref<TerminalController | null>(null)
const socket = ref<WebSocket | null>(null)
const socketState = ref('未连接')
const fullscreen = ref(false)

onMounted(() => {
  void connect()
})

onBeforeUnmount(() => {
  void disconnect()
})

async function connect(): Promise<void> {
  if (connecting.value) return
  connecting.value = true
  connectError.value = ''
  ready.value = false
  try {
    const response = await openWorkbenchChannel({
      environment: props.environment,
      resource_id: props.resource.id,
      node: boundNode.value || selectedNode.value,
      session_id: props.sessionId,
    })
    channelId.value = response.channel_id
    activeNode.value = response.node
    ready.value = true
    await nextTick()
    if (kind.value === 'SSH') openTerminal()
    if (kind.value === 'S3') await loadS3()
    if (kind.value === 'SFTP') await loadSftp()
    if (kind.value === 'REDIS') await loadRedisKeys()
  } catch (caught) {
    connectError.value = errorMessage(caught, '打开资源失败')
  } finally {
    connecting.value = false
  }
}

async function disconnect(): Promise<void> {
  closeSocket()
  term.value?.dispose()
  term.value = null
  const id = channelId.value
  channelId.value = ''
  activeNode.value = ''
  ready.value = false
  if (!id) return
  try {
    await closeWorkbenchChannel(id)
  } catch (caught) {
    connectError.value = errorMessage(caught, '关闭资源通道失败')
  }
}

async function reconnect(): Promise<void> {
  await disconnect()
  await connect()
}

function openTerminal(): void {
  if (!termEl.value) return
  const controller = createTerminal(termEl.value)
  term.value = controller
  controller.onData((data) => {
    if (socket.value?.readyState === WebSocket.OPEN) socket.value.send(new TextEncoder().encode(data))
  })
  controller.onResize(({ cols, rows }) => {
    if (socket.value?.readyState === WebSocket.OPEN) socket.value.send(JSON.stringify({ type: 'resize', cols, rows }))
  })
  connectSocket()
}

function connectSocket(): void {
  closeSocket()
  socketState.value = '连接中'
  const next = new WebSocket(workbenchSshWsUrl(channelId.value))
  next.binaryType = 'arraybuffer'
  next.onopen = () => {
    socketState.value = '已连接'
    term.value?.focus()
  }
  next.onmessage = (event) => {
    handleSocketMessage(event.data)
  }
  next.onclose = () => {
    socketState.value = '已断开'
  }
  socket.value = next
}

function closeSocket(): void {
  if (!socket.value) return
  socket.value.onclose = null
  socket.value.close()
  socket.value = null
  socketState.value = '已断开'
}

function handleSocketMessage(data: unknown): void {
  if (typeof data === 'string') {
    try {
      const parsed = JSON.parse(data) as { type?: string; message?: string }
      if (parsed.type === 'error') {
        term.value?.write(new TextEncoder().encode(`\r\n${parsed.message ?? '连接错误'}\r\n`))
        return
      }
    } catch {
      // Plain terminal output is not JSON; it is written through below.
    }
    term.value?.write(new TextEncoder().encode(data))
    return
  }
  if (data instanceof ArrayBuffer) {
    term.value?.write(new Uint8Array(data))
    return
  }
  if (data instanceof Blob) {
    void data.arrayBuffer().then((buffer) => term.value?.write(new Uint8Array(buffer)))
  }
}

async function copyTerminal(): Promise<void> {
  const selection = term.value?.selection() ?? ''
  if (!selection) return
  await navigator.clipboard.writeText(selection)
}

async function pasteTerminal(): Promise<void> {
  const text = await navigator.clipboard.readText()
  term.value?.paste(text)
}

function clearTerminal(): void {
  term.value?.clear()
  term.value?.focus()
}

function toggleFullscreen(): void {
  fullscreen.value = !fullscreen.value
  void nextTick(() => term.value?.fit())
}

async function runSql(): Promise<void> {
  if (!channelId.value || sqlBusy.value) return
  sqlBusy.value = true
  sqlError.value = ''
  try {
    sqlResult.value = await workbenchSqlQuery(channelId.value, sql.value)
  } catch (caught) {
    sqlError.value = errorMessage(caught, 'SQL 查询失败')
  } finally {
    sqlBusy.value = false
  }
}

function cellText(value: unknown): string {
  if (value === null || value === undefined) return 'NULL'
  if (typeof value === 'object') return JSON.stringify(value)
  return String(value)
}

async function loadS3(): Promise<void> {
  if (!channelId.value) return
  s3Busy.value = true
  s3Error.value = ''
  try {
    const result = await workbenchS3Objects(channelId.value, s3Prefix.value)
    s3Objects.value = result.objects
    s3NextToken.value = result.next_token ?? ''
  } catch (caught) {
    s3Error.value = errorMessage(caught, 'S3 列表失败')
  } finally {
    s3Busy.value = false
  }
}

async function loadMoreS3(): Promise<void> {
  if (!channelId.value || !s3NextToken.value || s3Busy.value) return
  s3Busy.value = true
  s3Error.value = ''
  try {
    const result = await workbenchS3Objects(channelId.value, s3Prefix.value, s3NextToken.value)
    s3Objects.value = [...s3Objects.value, ...result.objects]
    s3NextToken.value = result.next_token ?? ''
  } catch (caught) {
    s3Error.value = errorMessage(caught, 'S3 加载更多失败')
  } finally {
    s3Busy.value = false
  }
}

async function downloadS3(object: WorkbenchObject): Promise<void> {
  if (!channelId.value) return
  try {
    const response = await fetch(workbenchS3DownloadUrl(channelId.value, object.key))
    if (!response.ok) throw new Error(`下载失败（${response.status}）`)
    saveBlob(object.key.split('/').pop() ?? 'download', await response.blob())
  } catch (caught) {
    s3Error.value = errorMessage(caught, 'S3 下载失败')
  }
}

async function loadSftp(): Promise<void> {
  if (!channelId.value) return
  sftpBusy.value = true
  sftpError.value = ''
  try {
    const result = await workbenchSftpList(channelId.value, sftpPath.value)
    sftpObjects.value = result.objects
  } catch (caught) {
    sftpError.value = errorMessage(caught, 'SFTP 目录读取失败')
  } finally {
    sftpBusy.value = false
  }
}

async function openSftpEntry(entry: WorkbenchObject): Promise<void> {
  if (!entry.is_dir) return
  sftpPath.value = entry.key
  sftpPreview.value = null
  await loadSftp()
}

async function downloadSftp(entry: WorkbenchObject): Promise<void> {
  if (!channelId.value) return
  try {
    const result = await workbenchSftpDownload(channelId.value, entry.key)
    saveBlob(entry.key.split('/').pop() ?? 'download', new Blob([base64ToBytes(result.data).buffer as ArrayBuffer]))
  } catch (caught) {
    sftpError.value = errorMessage(caught, 'SFTP 下载失败')
  }
}

async function openSftpFile(entry: WorkbenchObject): Promise<void> {
  if (!channelId.value) return
  sftpError.value = ''
  try {
    const result = await workbenchSftpDownload(channelId.value, entry.key)
    const bytes = base64ToBytes(result.data)
    if (bytes.length > SFTP_PREVIEW_LIMIT) {
      sftpPreview.value = null
      sftpError.value = '文件超过 512 KiB，请下载后查看'
      return
    }
    if (bytes.includes(0)) {
      sftpPreview.value = null
      sftpError.value = '二进制文件无法预览，请下载查看'
      return
    }
    sftpPreview.value = {
      path: entry.key,
      content: new TextDecoder().decode(bytes),
      language: entry.key.toLowerCase().endsWith('.sql') ? 'sql' : 'text',
    }
  } catch (caught) {
    sftpPreview.value = null
    sftpError.value = errorMessage(caught, 'SFTP 文件读取失败')
  }
}

async function uploadSftp(event: Event): Promise<void> {
  const input = event.target as HTMLInputElement
  const file = input.files?.[0]
  if (!file || !channelId.value) return
  try {
    const bytes = new Uint8Array(await file.arrayBuffer())
    const path = sftpPath.value.endsWith('/') ? `${sftpPath.value}${file.name}` : `${sftpPath.value}/${file.name}`
    await workbenchSftpUpload(channelId.value, path, bytesToBase64(bytes))
    input.value = ''
    await loadSftp()
  } catch (caught) {
    sftpError.value = errorMessage(caught, 'SFTP 上传失败')
  }
}

function base64ToBytes(value: string): Uint8Array {
  const raw = atob(value)
  const bytes = new Uint8Array(raw.length)
  for (let index = 0; index < raw.length; index++) bytes[index] = raw.charCodeAt(index)
  return bytes
}

function bytesToBase64(bytes: Uint8Array): string {
  let raw = ''
  for (const byte of bytes) raw += String.fromCharCode(byte)
  return btoa(raw)
}

function saveBlob(name: string, blob: Blob): void {
  const url = URL.createObjectURL(blob)
  const link = document.createElement('a')
  link.href = url
  link.download = name
  link.click()
  URL.revokeObjectURL(url)
}

async function loadRedisKeys(): Promise<void> {
  if (!channelId.value) return
  redisBusy.value = true
  redisError.value = ''
  try {
    const result = await workbenchRedisKeys(channelId.value, redisPattern.value)
    redisKeys.value = result.keys
  } catch (caught) {
    redisError.value = errorMessage(caught, 'Redis key 读取失败')
  } finally {
    redisBusy.value = false
  }
}

async function selectRedisKey(key: string): Promise<void> {
  if (!channelId.value) return
  redisBusy.value = true
  redisError.value = ''
  try {
    redisValue.value = await workbenchRedisGet(channelId.value, key)
  } catch (caught) {
    redisError.value = errorMessage(caught, 'Redis 值读取失败')
  } finally {
    redisBusy.value = false
  }
}

const redisValueText = computed(() => JSON.stringify(redisValue.value?.value ?? null, null, 2))

function formatSize(size: number): string {
  if (size < 1024) return `${size} B`
  if (size < 1024 * 1024) return `${(size / 1024).toFixed(1)} KB`
  return `${(size / 1024 / 1024).toFixed(1)} MB`
}

function formatDate(value: number | string | null | undefined): string {
  if (value === null || value === undefined || value === '') return '—'
  if (typeof value === 'number') return formatTimestamp(value)
  return value
}
</script>

<template>
  <div class="resource-panel" :class="{ 'panel-fullscreen': fullscreen, embedded }" data-test="resource-workbench-panel">
    <div class="tag-row">
      <span class="chip">{{ environment || '全局' }}</span>
      <span class="chip">{{ kind }}<template v-if="kind === 'SQL'"> · {{ dialect }}</template></span>
      <span class="chip">{{ resource.mode }}</span>
      <span class="chip" data-test="workbench-active-node">{{ activeNodeLabel }}</span>
      <label v-if="environment" class="hint">执行节点
        <select v-model="selectedNode" class="inline-input" data-test="workbench-node-select" :disabled="Boolean(boundNode)">
          <option value="">自动</option>
          <option v-for="node in nodes" :key="node" :value="node">{{ node }}</option>
        </select>
      </label>
      <span class="sp"></span>
      <button type="button" class="btn btn-sm" data-test="workbench-reconnect" :disabled="connecting" @click="reconnect">重新连接</button>
      <button type="button" class="btn btn-ghost btn-sm" data-test="workbench-disconnect" @click="disconnect">断开</button>
    </div>
    <p v-if="connectError" class="error-line" data-test="workbench-error">{{ connectError }}</p>
    <p v-else-if="connecting" class="hint" data-test="workbench-connecting">正在连接…</p>

    <template v-if="ready && kind === 'SQL'">
      <div data-test="workbench-pane-sql">
        <CodeEditor v-model="sql" language="sql" test-id="sql-input" @run="runSql" />
        <div class="tag-row">
          <span class="chip">只读模式</span>
          <span class="hint">执行层拒绝写语句与多语句</span>
          <span class="sp"></span>
          <button type="button" class="btn btn-primary btn-sm" data-test="sql-run" :disabled="sqlBusy" @click="runSql">运行</button>
        </div>
        <p v-if="sqlError" class="error-line" data-test="sql-error">{{ sqlError }}</p>
        <table v-if="sqlResult" class="tbl" data-test="sql-result">
          <thead><tr><th v-for="column in sqlResult.columns" :key="column">{{ column }}</th></tr></thead>
          <tbody><tr v-for="(row, rowIndex) in sqlResult.rows" :key="rowIndex"><td v-for="(cell, cellIndex) in row" :key="cellIndex" class="mono">{{ cellText(cell) }}</td></tr></tbody>
        </table>
        <p v-if="sqlResult?.truncated" class="hint" data-test="sql-truncated">结果已截断为 500 行。</p>
      </div>
    </template>

    <template v-if="ready && kind === 'SSH'">
      <div data-test="workbench-pane-ssh">
        <div class="tag-row">
          <span class="chip" data-test="ssh-status">{{ socketState }}</span>
          <span class="sp"></span>
          <button type="button" class="btn btn-sm" data-test="ssh-copy" @click="copyTerminal">复制</button>
          <button type="button" class="btn btn-sm" data-test="ssh-paste" @click="pasteTerminal">粘贴</button>
          <button type="button" class="btn btn-sm" data-test="ssh-clear" @click="clearTerminal">清屏</button>
          <button type="button" class="btn btn-sm" data-test="ssh-fullscreen" @click="toggleFullscreen">{{ fullscreen ? '退出全屏' : '全屏' }}</button>
        </div>
        <div ref="termEl" class="term" data-test="ssh-terminal"></div>
      </div>
    </template>

    <template v-if="ready && kind === 'S3'">
      <div data-test="workbench-pane-s3">
        <div class="tag-row">
          <input v-model="s3Prefix" class="inline-input" placeholder="prefix" data-test="s3-prefix" />
          <button type="button" class="btn btn-sm" data-test="s3-refresh" :disabled="s3Busy" @click="loadS3">刷新</button>
        </div>
        <p v-if="s3Error" class="error-line" data-test="s3-error">{{ s3Error }}</p>
        <table class="tbl" data-test="s3-table">
          <thead><tr><th>对象</th><th>大小</th><th>修改时间</th><th></th></tr></thead>
          <tbody>
            <tr v-for="object in s3Objects" :key="object.key">
              <td class="mono">{{ object.key }}</td><td class="mono">{{ formatSize(object.size) }}</td><td class="mono">{{ formatDate(object.modified_at) }}</td>
              <td><button type="button" class="btn btn-sm" data-test="s3-download" @click="downloadS3(object)">下载</button></td>
            </tr>
            <tr v-if="!s3Objects.length"><td colspan="4">暂无对象</td></tr>
          </tbody>
        </table>
        <button v-if="s3NextToken" type="button" class="btn btn-sm" data-test="s3-more" :disabled="s3Busy" @click="loadMoreS3">加载更多</button>
      </div>
    </template>

    <template v-if="ready && kind === 'SFTP'">
      <div data-test="workbench-pane-sftp">
        <div class="tag-row">
          <input v-model="sftpPath" class="inline-input" placeholder="/" data-test="sftp-path" />
          <button type="button" class="btn btn-sm" data-test="sftp-go" :disabled="sftpBusy" @click="loadSftp">打开</button>
          <input type="file" data-test="sftp-upload" @change="uploadSftp" />
        </div>
        <p v-if="sftpError" class="error-line" data-test="sftp-error">{{ sftpError }}</p>
        <table class="tbl" data-test="sftp-table">
          <thead><tr><th>名称</th><th>大小</th><th>修改时间</th><th></th></tr></thead>
          <tbody>
            <tr v-for="entry in sftpObjects" :key="entry.key">
              <td class="mono"><button v-if="entry.is_dir" type="button" class="link-button" data-test="sftp-dir" @click="openSftpEntry(entry)">{{ entry.name || entry.key }}</button><span v-else>{{ entry.name || entry.key }}</span></td>
              <td class="mono">{{ formatSize(entry.size) }}</td><td class="mono">{{ formatDate(entry.modified_at) }}</td>
              <td><button v-if="!entry.is_dir" type="button" class="btn btn-sm" data-test="sftp-open" @click="openSftpFile(entry)">打开</button><button v-if="!entry.is_dir" type="button" class="btn btn-sm" data-test="sftp-download" @click="downloadSftp(entry)">下载</button></td>
            </tr>
            <tr v-if="!sftpObjects.length"><td colspan="4">目录为空</td></tr>
          </tbody>
        </table>
        <div v-if="sftpPreview" class="sftp-preview" data-test="sftp-preview">
          <div class="tag-row"><span class="mono">{{ sftpPreview.path }}</span><span class="sp"></span><button type="button" class="btn btn-sm" data-test="sftp-preview-close" @click="sftpPreview = null">关闭</button></div>
          <CodeEditor :model-value="sftpPreview.content" :language="sftpPreview.language" readonly test-id="sftp-preview-editor" />
        </div>
      </div>
    </template>

    <template v-if="ready && kind === 'REDIS'">
      <div data-test="workbench-pane-redis">
        <div class="tag-row">
          <input v-model="redisPattern" class="inline-input" placeholder="*" data-test="redis-pattern" />
          <button type="button" class="btn btn-sm" data-test="redis-search" :disabled="redisBusy" @click="loadRedisKeys">搜索</button>
        </div>
        <p v-if="redisError" class="error-line" data-test="redis-error">{{ redisError }}</p>
        <div class="redis-layout">
          <ul class="redis-keys" data-test="redis-keys">
            <li v-for="key in redisKeys" :key="key"><button type="button" class="link-button" data-test="redis-key" @click="selectRedisKey(key)">{{ key }}</button></li>
            <li v-if="!redisKeys.length" class="hint">没有匹配的 key</li>
          </ul>
          <pre v-if="redisValue" class="mono" data-test="redis-value">{{ redisValue.key }}（{{ redisValue.kind }}）\n{{ redisValueText }}</pre>
        </div>
      </div>
    </template>
  </div>
</template>
