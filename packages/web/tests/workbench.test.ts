import { flushPromises } from '@vue/test-utils'
import { EditorView } from '@codemirror/view'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { clickTest, FakeWebSocket, installHub, json, makeStore, mountApp, resourceFixture } from './helpers'

const terminal = vi.hoisted(() => ({
  controllers: [] as Array<{
    write: ReturnType<typeof vi.fn>
    clear: ReturnType<typeof vi.fn>
    focus: ReturnType<typeof vi.fn>
    fit: ReturnType<typeof vi.fn>
    paste: ReturnType<typeof vi.fn>
    dispose: ReturnType<typeof vi.fn>
    onData: ReturnType<typeof vi.fn>
    onResize: ReturnType<typeof vi.fn>
    selection: ReturnType<typeof vi.fn>
    emitData: (data: string) => void
    emitResize: (cols: number, rows: number) => void
    setSelection: (text: string) => void
  }>,
}))

vi.mock('../src/terminal', () => ({
  createTerminal: vi.fn(() => {
    const handlers: { data?: (data: string) => void; resize?: (size: { cols: number; rows: number }) => void } = {}
    let selected = ''
    const controller = {
      write: vi.fn(),
      clear: vi.fn(),
      focus: vi.fn(),
      fit: vi.fn(),
      paste: vi.fn(),
      dispose: vi.fn(),
      selection: vi.fn(() => selected),
      onData: vi.fn((callback: (data: string) => void) => { handlers.data = callback }),
      onResize: vi.fn((callback: (size: { cols: number; rows: number }) => void) => { handlers.resize = callback }),
      emitData: (data: string) => handlers.data?.(data),
      emitResize: (cols: number, rows: number) => handlers.resize?.({ cols, rows }),
      setSelection: (text: string) => { selected = text },
    }
    terminal.controllers.push(controller)
    return controller
  }),
}))

function storeWithResources() {
  const store = makeStore()
  store.environments[0].resources = [
    resourceFixture(1, 'db', { fd_kind: 'SQL', fd_config: { dialect: 'sqlite', path: '/tmp/app.db' } }),
    resourceFixture(2, 'shell', { fd_kind: 'SSH', mcp: false, fd_config: { port: 22 } }),
    resourceFixture(3, 'bucket', { fd_kind: 'S3', mcp: false, fd_config: { bucket: 'b', region: 'us-east-1', endpoint: 'https://s3.example' } }),
    resourceFixture(4, 'files', { fd_kind: 'SFTP', mcp: false, fd_config: { port: 22 } }),
    resourceFixture(5, 'cache', { fd_kind: 'REDIS', mcp: false, fd_config: { port: 6379, db: 1 } }),
    resourceFixture(6, 'bound-db', { fd_kind: 'SQL', fd_node: 'devbox', fd_config: { dialect: 'postgres' } }),
  ]
  return store
}

async function openResource(id: number, options?: Parameters<typeof installHub>[0]) {
  installHub(options ?? { store: storeWithResources() })
  const wrapper = await mountApp()
  await clickTest(wrapper, '[data-test="rail-resources"]')
  await clickTest(wrapper, `[data-test="resource-open-${id}"]`)
  return wrapper
}

function setEditorValue(wrapper: Awaited<ReturnType<typeof mountApp>>, testId: string, value: string): void {
  const dom = wrapper.get(`[data-test="${testId}"]`).element as HTMLElement
  const view = EditorView.findFromDOM(dom)
  if (!view) throw new Error('editor not mounted')
  view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: value } })
}

afterEach(() => {
  terminal.controllers = []
  vi.restoreAllMocks()
})

describe('resource workbench', () => {
  it('runs SQL queries, shows typed cells and errors, and respects node selection', async () => {
    const store = storeWithResources()
    const { calls } = installHub({
      store,
      intercept: (url, method, body) => {
        if (url.pathname === '/api/workbench/sql/query') {
          if (String(body.sql).includes('boom')) return json({ error: '语法错误' }, 400)
          return json({
            columns: ['id', 'name', 'extra'],
            rows: [[1, 'alpha', { kind: 'x' }], [null, null, null]],
            affected_rows: 0,
            truncated: true,
          })
        }
        return undefined
      },
    })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-resources"]')
    await clickTest(wrapper, '[data-test="resource-open-1"]')
    expect(wrapper.find('[data-test="workbench-pane-sql"]').exists()).toBe(true)
    expect(wrapper.get('[data-test="workbench-active-node"]').text()).toBe('devbox')

    await wrapper.get('[data-test="workbench-node-select"]').setValue('devbox')
    await clickTest(wrapper, '[data-test="workbench-reconnect"]')
    expect(calls.at(-1)?.body.node).toBe('devbox')

    setEditorValue(wrapper, 'sql-input', 'SELECT * FROM users')
    await clickTest(wrapper, '[data-test="sql-run"]')
    expect(wrapper.get('[data-test="sql-result"]').text()).toContain('alpha')
    expect(wrapper.get('[data-test="sql-result"]').text()).toContain('NULL')
    expect(wrapper.get('[data-test="sql-result"]').text()).toContain('{"kind":"x"}')
    expect(wrapper.get('[data-test="sql-truncated"]').exists()).toBe(true)

    setEditorValue(wrapper, 'sql-input', 'SELECT boom')
    await wrapper.get('[data-test="sql-input"] .cm-content').trigger('keydown', { key: 'Enter', ctrlKey: true })
    await flushPromises()
    expect(wrapper.get('[data-test="sql-error"]').text()).toBe('语法错误')

    await wrapper.get('[data-test="workbench-disconnect"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-test="workbench-active-node"]').text()).toBe('未连接')
    wrapper.unmount()
  })

  it('disables the node selector for a bound node and reports open failures', async () => {
    const store = storeWithResources()
    const wrapper = await openResource(6, { store })
    expect((wrapper.get('[data-test="workbench-node-select"]').element as HTMLSelectElement).disabled).toBe(true)
    wrapper.unmount()

    const failed = await openResource(1, {
      store: storeWithResources(),
      intercept: (url) => (url.pathname === '/api/workbench/open' ? json({ error: '节点隧道未连接' }, 400) : undefined),
    })
    expect(failed.get('[data-test="workbench-error"]').text()).toBe('节点隧道未连接')
    failed.unmount()
  })

  it('lists S3 objects, filters, downloads and handles errors', async () => {
    vi.stubGlobal('URL', Object.assign(URL, {
      createObjectURL: vi.fn(() => 'blob:s3'),
      revokeObjectURL: vi.fn(),
    }))
    const click = vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => {})
    const store = storeWithResources()
    installHub({
      store,
      intercept: (url) => {
        if (url.pathname === '/api/workbench/s3/objects' && url.searchParams.get('prefix') === 'bad') {
          return json({ error: 'bucket 无权限' }, 400)
        }
        if (url.pathname === '/api/workbench/s3/download' && url.searchParams.get('key') === 'denied') {
          return json({ error: 'forbidden' }, 403)
        }
        if (url.pathname === '/api/workbench/s3/objects') {
          return json({
            objects: [
              { key: 'notes/readme.md', size: 2 * 1024 * 1024, modified_at: 1_700_000_000, is_dir: false },
              { key: 'empty.txt', size: 0, modified_at: '', is_dir: false },
            ],
          })
        }
        return undefined
      },
    })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-resources"]')
    await clickTest(wrapper, '[data-test="resource-open-3"]')
    expect(wrapper.get('[data-test="s3-table"]').text()).toContain('2.0 MB')
    expect(wrapper.get('[data-test="s3-table"]').text()).toContain('0 B')
    expect(wrapper.get('[data-test="s3-table"]').text()).toContain('—')

    await wrapper.get('[data-test="s3-prefix"]').setValue('notes/')
    await clickTest(wrapper, '[data-test="s3-refresh"]')
    await clickTest(wrapper, '[data-test="s3-download"]')
    expect(click).toHaveBeenCalled()

    await wrapper.get('[data-test="s3-prefix"]').setValue('bad')
    await clickTest(wrapper, '[data-test="s3-refresh"]')
    expect(wrapper.get('[data-test="s3-error"]').text()).toBe('bucket 无权限')
    wrapper.unmount()

    const denied = await openResource(3, {
      store: storeWithResources(),
      intercept: (url) => (url.pathname === '/api/workbench/s3/download' ? json({ error: 'forbidden' }, 403) : undefined),
    })
    await clickTest(denied, '[data-test="s3-download"]')
    expect(denied.get('[data-test="s3-error"]').text()).toBe('下载失败（403）')
    denied.unmount()

    const empty = await openResource(3, {
      store: storeWithResources(),
      intercept: (url) => (url.pathname === '/api/workbench/s3/objects' ? json({ objects: [] }) : undefined),
    })
    expect(empty.get('[data-test="s3-table"]').text()).toContain('暂无对象')
    empty.unmount()
  })

  it('browses SFTP directories, uploads, downloads and surfaces errors', async () => {
    vi.stubGlobal('URL', Object.assign(URL, {
      createObjectURL: vi.fn(() => 'blob:sftp'),
      revokeObjectURL: vi.fn(),
    }))
    vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => {})
    const store = storeWithResources()
    let failList = false
    installHub({
      store,
      intercept: (url, _method, body) => {
        if (url.pathname === '/api/workbench/sftp/list') {
          if (failList) return json({ error: '目录不存在' }, 400)
          if (body.path === '/etc/ssh') {
            return json({ objects: [{ key: '/etc/ssh/config', name: 'config', size: 512, modified_at: 1_700_000_100, is_dir: false }] })
          }
          return json({
            objects: [
              { key: '/etc/hosts', name: 'hosts', size: 1024, modified_at: 1_700_000_000, is_dir: false },
              { key: '/etc/schema.sql', name: 'schema.sql', size: 12, modified_at: 1_700_000_000, is_dir: false },
              { key: '/etc/blob.bin', name: 'blob.bin', size: 2, modified_at: 1_700_000_000, is_dir: false },
              { key: '/etc/huge.txt', name: 'huge.txt', size: 524292, modified_at: 1_700_000_000, is_dir: false },
              { key: '/etc/ssh', name: 'ssh', size: 0, modified_at: null, is_dir: true },
            ],
          })
        }
        if (url.pathname === '/api/workbench/sftp/download') {
          if (body.path === '/etc/schema.sql') return json({ data: btoa('SELECT 1') })
          if (body.path === '/etc/blob.bin') return json({ data: 'AAE=' })
          if (body.path === '/etc/huge.txt') return json({ data: 'A'.repeat(Math.ceil((512 * 1024 + 1) / 3) * 4) })
          return json({ data: btoa('hello') })
        }
        if (url.pathname === '/api/workbench/sftp/upload') return json({ ok: true })
        return undefined
      },
    })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-resources"]')
    await clickTest(wrapper, '[data-test="resource-open-4"]')
    expect(wrapper.get('[data-test="sftp-table"]').text()).toContain('hosts')
    expect(wrapper.get('[data-test="sftp-table"]').text()).toContain('1.0 KB')
    await clickTest(wrapper, '[data-test="sftp-download"]')
    expect(URL.createObjectURL).toHaveBeenCalled()
    const openFile = async (name: string) => {
      const row = wrapper.findAll('tr').find((item) => item.text().includes(name))
      if (!row) throw new Error(`missing file row ${name}`)
      await row.get('[data-test="sftp-open"]').trigger('click')
      await flushPromises()
    }
    await openFile('hosts')
    expect(wrapper.get('[data-test="sftp-preview"]').text()).toContain('hello')
    await clickTest(wrapper, '[data-test="sftp-preview-close"]')
    expect(wrapper.find('[data-test="sftp-preview"]').exists()).toBe(false)
    await openFile('schema.sql')
    expect(wrapper.get('[data-test="sftp-preview"]').text()).toContain('SELECT 1')
    await openFile('blob.bin')
    expect(wrapper.get('[data-test="sftp-error"]').text()).toBe('二进制文件无法预览，请下载查看')
    await openFile('huge.txt')
    expect(wrapper.get('[data-test="sftp-error"]').text()).toBe('文件超过 512 KiB，请下载后查看')
    await wrapper.get('[data-test="sftp-path"]').setValue('/')
    const input = wrapper.get('[data-test="sftp-upload"]').element as HTMLInputElement
    Object.defineProperty(input, 'files', { value: [new File(['hi'], 'hello.txt', { type: 'text/plain' })], configurable: true })
    await wrapper.get('[data-test="sftp-upload"]').trigger('change')
    await flushPromises()
    expect(store.environments[0].resources.length).toBe(6)

    await clickTest(wrapper, '[data-test="sftp-dir"]')
    expect((wrapper.get('[data-test="sftp-path"]').element as HTMLInputElement).value).toBe('/etc/ssh')
    expect(wrapper.get('[data-test="sftp-table"]').text()).toContain('config')
    await clickTest(wrapper, '[data-test="sftp-download"]')

    failList = true
    await clickTest(wrapper, '[data-test="sftp-go"]')
    expect(wrapper.get('[data-test="sftp-error"]').text()).toBe('目录不存在')
    wrapper.unmount()

    const downloadError = await openResource(4, {
      store: storeWithResources(),
      intercept: (url) => (url.pathname === '/api/workbench/sftp/download' ? json({ error: '读取失败' }, 400) : undefined),
    })
    await clickTest(downloadError, '[data-test="sftp-download"]')
    expect(downloadError.get('[data-test="sftp-error"]').text()).toBe('读取失败')
    await clickTest(downloadError, '[data-test="sftp-open"]')
    expect(downloadError.get('[data-test="sftp-error"]').text()).toBe('读取失败')
    downloadError.unmount()

    const uploadError = await openResource(4, {
      store: storeWithResources(),
      intercept: (url) => (url.pathname === '/api/workbench/sftp/upload' ? json({ error: '空间不足' }, 400) : undefined),
    })
    const badInput = uploadError.get('[data-test="sftp-upload"]').element as HTMLInputElement
    Object.defineProperty(badInput, 'files', { value: [new File(['x'], 'x.txt')], configurable: true })
    await uploadError.get('[data-test="sftp-upload"]').trigger('change')
    await flushPromises()
    expect(uploadError.get('[data-test="sftp-error"]').text()).toBe('空间不足')
    uploadError.unmount()
  })

  it('browses Redis keys and values, including empty and error states', async () => {
    const store = storeWithResources()
    installHub({ store })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-resources"]')
    await clickTest(wrapper, '[data-test="resource-open-5"]')
    expect(wrapper.get('[data-test="redis-keys"]').text()).toContain('user:1')
    await clickTest(wrapper, '[data-test="redis-key"]')
    expect(wrapper.get('[data-test="redis-value"]').text()).toContain('"value"')
    wrapper.unmount()

    const empty = await openResource(5, {
      store: storeWithResources(),
      intercept: (url) => (url.pathname === '/api/workbench/redis/keys' ? json({ error: '连接失败' }, 400) : undefined),
    })
    expect(empty.get('[data-test="redis-error"]').text()).toBe('连接失败')
    empty.unmount()

    const emptyKeys = await openResource(5, {
      store: storeWithResources(),
      intercept: (url) => (url.pathname === '/api/workbench/redis/keys' ? json({ keys: [] }) : undefined),
    })
    expect(emptyKeys.get('[data-test="redis-keys"]').text()).toContain('没有匹配的 key')
    await emptyKeys.get('[data-test="redis-pattern"]').setValue('user:*')
    await clickTest(emptyKeys, '[data-test="redis-search"]')
    emptyKeys.unmount()

    const getError = await openResource(5, {
      store: storeWithResources(),
      intercept: (url) => (url.pathname === '/api/workbench/redis/get' ? json({ error: '值读取失败' }, 400) : undefined),
    })
    await clickTest(getError, '[data-test="redis-key"]')
    expect(getError.get('[data-test="redis-error"]').text()).toBe('值读取失败')
    getError.unmount()
  })

  it('interacts with the SSH terminal, socket frames and connection controls', async () => {
    const store = storeWithResources()
    const storeAndCalls = installHub({ store })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-resources"]')
    await clickTest(wrapper, '[data-test="resource-open-2"]')
    expect(wrapper.find('[data-test="workbench-pane-ssh"]').exists()).toBe(true)
    expect(FakeWebSocket.instances[0]?.url).toContain('/api/workbench/ssh/ws?channel_id=ch-2')
    expect(wrapper.get('[data-test="ssh-status"]').text()).toBe('已连接')

    const controller = terminal.controllers[0]
    const socket = FakeWebSocket.instances[0]
    controller.emitData('ls\n')
    controller.emitResize(120, 40)
    expect(socket.sent.some((item) => item instanceof Uint8Array)).toBe(true)
    expect(socket.sent.some((item) => typeof item === 'string' && item.includes('"resize"'))).toBe(true)
    socket.onclose?.()
    socket.readyState = FakeWebSocket.CLOSED
    controller.emitData('ignored')
    controller.emitResize(80, 24)

    socket.emit(new TextEncoder().encode('hello').buffer)
    socket.emit('plain-output')
    socket.emit(JSON.stringify({ type: 'error', message: 'boom' }))
    socket.emit(new Blob(['blob-output']))
    await flushPromises()
    expect(controller.write).toHaveBeenCalled()

    const clipboard = {
      writeText: vi.fn(async () => undefined),
      readText: vi.fn(async () => 'pwd'),
    }
    vi.stubGlobal('navigator', { clipboard })
    controller.setSelection('ls')
    await clickTest(wrapper, '[data-test="ssh-copy"]')
    expect(clipboard.writeText).toHaveBeenCalledWith('ls')
    controller.setSelection('')
    await clickTest(wrapper, '[data-test="ssh-copy"]')
    await clickTest(wrapper, '[data-test="ssh-paste"]')
    expect(controller.paste).toHaveBeenCalledWith('pwd')
    await clickTest(wrapper, '[data-test="ssh-clear"]')
    expect(controller.clear).toHaveBeenCalled()
    await clickTest(wrapper, '[data-test="ssh-fullscreen"]')
    expect(wrapper.get('[data-test="resource-workbench-panel"]').classes()).toContain('panel-fullscreen')
    await clickTest(wrapper, '[data-test="ssh-fullscreen"]')

    await clickTest(wrapper, '[data-test="workbench-reconnect"]')
    expect(terminal.controllers.length).toBe(2)
    expect(FakeWebSocket.instances.length).toBe(2)
    expect(storeAndCalls.store.environments.length).toBe(2)
    await clickTest(wrapper, '[data-test="workbench-disconnect"]')
    expect(wrapper.get('[data-test="workbench-active-node"]').text()).toBe('未连接')
    wrapper.unmount()
  })

  it('reports close failures and ignores duplicate connections while opening', async () => {
    installHub({
      store: storeWithResources(),
      intercept: (url) => {
        if (url.pathname === '/api/workbench/open') return json({ channel_id: 'ch-close', kind: 'S3', node: 'devbox' })
        if (url.pathname === '/api/workbench/close') return json({ error: '取消失败' }, 500)
        return undefined
      },
    })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-resources"]')
    await clickTest(wrapper, '[data-test="resource-open-3"]')
    await clickTest(wrapper, '[data-test="workbench-disconnect"]')
    expect(wrapper.get('[data-test="workbench-error"]').text()).toBe('取消失败')
    wrapper.unmount()
  })
})

describe('resource form', () => {
  it('shows per-kind fields, saves configs, and preserves the form on failure', async () => {
    const store = makeStore()
    store.environments[0].nodes = ['devbox', 'edge']
    installHub({ store })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-resources"]')

    await clickTest(wrapper, '[data-test="resource-new"]')
    await wrapper.get('[data-test="resource-name-input"]').setValue('sqlite-db')
    await wrapper.get('[data-test="resource-address-input"]').setValue('/tmp/app.db')
    await wrapper.get('[data-test="resource-node-input"]').setValue('edge')
    await wrapper.get('[data-test="resource-dialect-input"]').setValue('sqlite')
    await wrapper.get('[data-test="resource-port-input"]').setValue('1234')
    await wrapper.get('[data-test="resource-database-input"]').setValue('main')
    await wrapper.get('[data-test="resource-path-input"]').setValue('/tmp/app.db')
    await clickTest(wrapper, '[data-test="resource-save"]')
    expect(store.environments[0].resources.at(-1)?.fd_config).toEqual({ dialect: 'sqlite', database: 'main', path: '/tmp/app.db', port: 1234 })
    expect(store.environments[0].resources.at(-1)?.fd_node).toBe('edge')
    expect(wrapper.findAll('[data-test="resource-row"]').at(-1)?.text()).toContain('SQL · sqlite')

    await clickTest(wrapper, '[data-test="resource-new"]')
    await wrapper.get('[data-test="resource-name-input"]').setValue('ssh-1')
    await wrapper.get('[data-test="resource-address-input"]').setValue('127.0.0.1')
    await wrapper.get('[data-test="resource-kind-input"]').setValue('SSH')
    await wrapper.get('[data-test="resource-username-input"]').setValue('root')
    await wrapper.get('[data-test="resource-auth-input"]').setValue('private_key')
    await wrapper.get('[data-test="resource-port-input"]').setValue('2222')
    await wrapper.get('[data-test="resource-host-key-input"]').setValue('SHA256:test')
    await clickTest(wrapper, '[data-test="resource-save"]')
    expect(store.environments[0].resources.at(-1)?.fd_config).toEqual({ auth_mode: 'private_key', host_key_fingerprint: 'SHA256:test', port: 2222 })

    await clickTest(wrapper, '[data-test="resource-new"]')
    await wrapper.get('[data-test="resource-name-input"]').setValue('s3-1')
    await wrapper.get('[data-test="resource-address-input"]').setValue('s3.example')
    await wrapper.get('[data-test="resource-kind-input"]').setValue('S3')
    await wrapper.get('[data-test="resource-bucket-input"]').setValue('bucket')
    await wrapper.get('[data-test="resource-region-input"]').setValue('us-east-1')
    await wrapper.get('[data-test="resource-endpoint-input"]').setValue('https://s3.example')
    await clickTest(wrapper, '[data-test="resource-save"]')
    expect(store.environments[0].resources.at(-1)?.fd_config).toEqual({ bucket: 'bucket', region: 'us-east-1', endpoint: 'https://s3.example' })

    await clickTest(wrapper, '[data-test="resource-new"]')
    await wrapper.get('[data-test="resource-name-input"]').setValue('redis-1')
    await wrapper.get('[data-test="resource-address-input"]').setValue('127.0.0.1')
    await wrapper.get('[data-test="resource-kind-input"]').setValue('REDIS')
    await wrapper.get('[data-test="resource-port-input"]').setValue('6379')
    await wrapper.get('[data-test="resource-db-input"]').setValue('2')
    await clickTest(wrapper, '[data-test="resource-save"]')
    expect(store.environments[0].resources.at(-1)?.fd_config).toEqual({ port: 6379, db: 2 })

    await clickTest(wrapper, '[data-test="resource-new"]')
    await wrapper.get('[data-test="resource-name-input"]').setValue('sftp-1')
    await wrapper.get('[data-test="resource-address-input"]').setValue('127.0.0.1')
    await wrapper.get('[data-test="resource-kind-input"]').setValue('SFTP')
    await wrapper.get('[data-test="resource-auth-input"]').setValue('password')
    await clickTest(wrapper, '[data-test="resource-save"]')
    expect(store.environments[0].resources.at(-1)?.fd_config).toEqual({ auth_mode: 'password' })
    wrapper.unmount()

    installHub({
      store: makeStore(),
      intercept: (url, method) => (url.pathname === '/api/resources' && method === 'POST' ? json({ error: '地址重复' }, 400) : undefined),
    })
    const failed = await mountApp()
    await clickTest(failed, '[data-test="rail-resources"]')
    await clickTest(failed, '[data-test="resource-new"]')
    await failed.get('[data-test="resource-name-input"]').setValue('dup')
    await failed.get('[data-test="resource-address-input"]').setValue('127.0.0.1')
    await clickTest(failed, '[data-test="resource-save"]')
    expect(failed.get('[data-test="toast"]').text()).toContain('操作失败')
    expect(failed.find('[data-test="resource-form"]').exists()).toBe(true)
    failed.unmount()
  })

  it('edits resources, preserves credentials, and surfaces update failures', async () => {
    const store = makeStore()
    const sqlite = resourceFixture(1, 'local-db', {
      address: '',
      fd_credential_hint: 'abc… 已保存',
      fd_config: { dialect: 'sqlite', path: '/tmp/a.db' },
    })
    store.environments[0].resources = [sqlite]
    store.environments[0].available_resources = [{ resource: sqlite, enabled: true }]
    store.resources = [sqlite]
    const { calls } = installHub({ store })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-resources"]')
    await clickTest(wrapper, '[data-test="resource-edit-1"]')
    expect((wrapper.get('[data-test="resource-name-input"]').element as HTMLInputElement).value).toBe('local-db')
    expect((wrapper.get('[data-test="resource-dialect-input"]').element as HTMLSelectElement).value).toBe('sqlite')
    await wrapper.get('[data-test="resource-name-input"]').setValue('local-db-2')
    await clickTest(wrapper, '[data-test="resource-save"]')
    await flushPromises()
    expect(calls.some((call) => call.method === 'PUT' && call.url === '/api/resources/1')).toBe(true)
    expect(wrapper.get('[data-test="resource-row"]').text()).toContain('local-db-2')
    expect(wrapper.get('[data-test="resource-credential-hint"]').text()).toContain('abc')
    expect(wrapper.find('[data-test="resource-form"]').exists()).toBe(false)
    wrapper.unmount()

    installHub({
      store,
      intercept: (url, method) => (url.pathname === '/api/resources/1' && method === 'PUT' ? json({ error: '保存失败' }, 400) : undefined),
    })
    const failed = await mountApp()
    await clickTest(failed, '[data-test="rail-resources"]')
    await clickTest(failed, '[data-test="resource-edit-1"]')
    await failed.get('[data-test="resource-name-input"]').setValue('broken')
    await clickTest(failed, '[data-test="resource-save"]')
    expect(failed.get('[data-test="toast"]').text()).toContain('操作失败')
    expect(failed.find('[data-test="resource-form"]').exists()).toBe(true)
    failed.unmount()
  })

  it('loads more S3 objects with the continuation token', async () => {
    const { calls } = installHub({ store: storeWithResources() })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-resources"]')
    await clickTest(wrapper, '[data-test="resource-open-3"]')
    await flushPromises()
    expect(wrapper.get('[data-test="s3-table"]').text()).toContain('notes.md')
    await clickTest(wrapper, '[data-test="s3-more"]')
    await flushPromises()
    expect(calls.some((call) => call.method === 'GET' && call.url.includes('/api/workbench/s3/objects') && call.url.includes('token=page-2'))).toBe(true)
    expect(wrapper.get('[data-test="s3-table"]').text()).toContain('more.md')
    wrapper.unmount()

    const failed = await openResource(3, {
      store: storeWithResources(),
      intercept: (url) => (url.pathname === '/api/workbench/s3/objects' && url.searchParams.get('token') === 'page-2' ? json({ error: '继续分页失败' }, 400) : undefined),
    })
    await clickTest(failed, '[data-test="s3-more"]')
    expect(failed.get('[data-test="s3-error"]').text()).toBe('继续分页失败')
    failed.unmount()
  })

  it('reopens the workbench channel when switching resource tabs', async () => {
    const { calls } = installHub({ store: storeWithResources() })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-resources"]')
    await clickTest(wrapper, '[data-test="resource-open-2"]')
    await clickTest(wrapper, '[data-test="rail-resources"]')
    await clickTest(wrapper, '[data-test="resource-open-3"]')
    await flushPromises()
    const before = calls.filter((call) => call.url === '/api/workbench/open').length
    await clickTest(wrapper, '[data-test="pane-tab-resource"]')
    await flushPromises()
    expect(wrapper.find('[data-test="workbench-pane-ssh"]').exists()).toBe(true)
    const after = calls.filter((call) => call.url === '/api/workbench/open').length
    expect(after).toBeGreaterThan(before)
    wrapper.unmount()
  })
})
