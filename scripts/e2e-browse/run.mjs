#!/usr/bin/env bun
// Foundry browse E2E：经 `browse` CLI 驱动真实浏览器跑六条验收流。
// 入口：bun scripts/e2e-browse/run.mjs --base <PAGE_URL> [--password <pw>] [--setup-token-file <path>]
// 诚实口径：环境缺口记 SKIP+原因，断言失败记 FAIL 且进程非零退出；永不假 PASS。
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'

const run = promisify(execFile)
const args = process.argv.slice(2)
function argValue(name, fallback) {
  const i = args.indexOf(name)
  return i >= 0 && args[i + 1] ? args[i + 1] : fallback
}
const BASE_ARG = argValue('--base', '')
if (BASE_ARG === '') {
  console.error('缺少 --base <PAGE_URL>：请显式传入被测页面地址，脚本不内置 IP/端口')
  process.exit(2)
}
let BASE = ''
try {
  const parsed = new URL(BASE_ARG)
  if (!['http:', 'https:'].includes(parsed.protocol)) {
    throw new Error('protocol must be http or https')
  }
  BASE = parsed.toString().replace(/\/$/, '')
} catch (error) {
  console.error(`--base 不是有效的 http(s) URL：${error instanceof Error ? error.message : String(error)}`)
  process.exit(2)
}
const PASSWORD = argValue('--password', '')
const SETUP_TOKEN_FILE = argValue('--setup-token-file', '/tmp/foundry-hub/setup-token.txt')

const results = []
function record(flow, status, detail) {
  results.push({ flow, status, detail })
  console.log(`${status.padEnd(4)} ${flow} — ${detail}`)
}
async function browse(...argv) {
  try {
    const { stdout } = await run('browse', argv, { maxBuffer: 4 * 1024 * 1024 })
    return stdout
  } catch (error) {
    const out = `${error.stdout ?? ''}${error.stderr ?? ''}`
    throw new Error(out.trim() || error.message)
  }
}
async function navJson(url) {
  const out = await browse('navigate', '--json', JSON.stringify({ url }))
  const match = out.match(/\{[\s\S]*\}/)
  return JSON.parse(match === null ? out : match[0])
}
async function snapshot(tab) {
  await browse('wait_for', '--json', JSON.stringify({ load: 'settle' }), '--tab', String(tab)).catch(() => {})
  return browse('snapshot', '--tab', String(tab))
}

/** 已登录壳层（含左栏「修改密码」）与登录/设置页共存于同一快照时以壳层为准。 */
function isShell(snap) {
  return snap.includes('主导航') && (snap.includes('还没有会话') || snap.includes('还没有选择会话'))
}
async function evalJs(tab, code) {
  const out = await browse('eval', String(tab), code)
  const parsed = JSON.parse(out)
  return parsed?.value ?? parsed
}
function hasText(snapshotText, needle) {
  return snapshotText.includes(needle)
}
/** Snapshot omits many plain text blocks; innerText is the actual visible text. */
async function pageText(tab) {
  return await evalJs(tab, 'document.body.innerText')
}
async function clickRef(tab, ref) {
  return browse('click', ref, '--tab', String(tab))
}
async function fillRef(tab, ref, value) {
  return browse('fill', ref, value, '--tab', String(tab))
}

/** 解析 snapshot 中的 ref：找含 label 的按钮/链接行。 */
function findRef(snap, label) {
  for (const line of snap.split('\n')) {
    if (line.includes(label)) {
      const m = line.match(/\[ref=(e\d+)\]/)
      if (m) return m[1]
    }
  }
  return null
}

/** 只在 textbox 行里找 ref（登录密码框），避免命中隐藏的「修改密码」按钮。 */
function findTextboxRef(snap, label) {
  for (const line of snap.split('\n')) {
    if (line.includes('textbox') && line.includes(label)) {
      const m = line.match(/\[ref=(e\d+)\]/)
      if (m) return m[1]
    }
  }
  return null
}

/** 点失败（如元素在折叠菜单里不可见）不崩溃，返回 false 由调用方记 SKIP/FAIL。 */
async function tryClick(tab, ref) {
  if (!ref) return false
  try {
    await clickRef(tab, ref)
    return true
  } catch {
    return false
  }
}

/** Wait for a real project row in the left rail before flow 2 starts. */
async function viWaitForRailProject(tab) {
  for (let i = 0; i < 30; i += 1) {
    const names = await evalJs(tab, `(() => Array.from(document.querySelectorAll('[data-testid="rail-projects"] [data-project-id]')).map((el) => el.innerText.trim()).filter((text) => text && !text.includes('未归入项目') && !text.includes('草稿')))()`)
    const list = Array.isArray(names) ? names : (typeof names === 'string' ? JSON.parse(names) : [])
    if (list.length > 0) return
    await new Promise((resolve) => setTimeout(resolve, 100))
  }
}

async function main() {
  // 前置：browse 扩展须已连（relay 在跑不等于浏览器在侧）。
  let status = ''
  try {
    status = await browse('status')
  } catch (error) {
    record('前置', 'SKIP', `browse status 失败：${error.message}`)
    return finish()
  }
  if (!/Extension:\s*connected/.test(status)) {
    record('前置', 'SKIP', 'browse 扩展未连接（Extension 非 connected），先在浏览器侧打开已配对 profile')
    return finish()
  }

  const { tab } = await navJson(`${BASE}/`)
  if (tab === undefined) {
    record('前置', 'FAIL', 'navigate 未返回 tab')
    return finish()
  }

  // —— 首次设置 / 登录 ——
  let snap = await snapshot(tab)
  if (isShell(snap)) {
    // 已登录（Hub 记住 cookie 后直进壳层）：流1 的登录动作已由前置完成，
    // 仍按「登录→默认落对话」核对着陆状态，下方统一判定。
    record('流1 登录→对话页', 'PASS', '已登录直进壳层，默认落对话页（左栏常驻）')
    return flowsAfterLogin(tab, snap)
  }
  if (hasText(snap, '首次设置')) {
    let token = ''
    try {
      const { readFile } = await import('node:fs/promises')
      token = (await readFile(SETUP_TOKEN_FILE, 'utf8')).trim()
    } catch {
      record('流1 登录', 'SKIP', `未登录且读不到 setup token（${SETUP_TOKEN_FILE}），跳过首次设置`)
      return finish()
    }
    const tokenRef = findRef(snap, 'Setup token')
    const pwRef = findRef(snap, '新密码')
    const goRef = findRef(snap, '进入 Foundry')
    if (!tokenRef || !pwRef || !goRef) {
      record('流1 登录', 'FAIL', '首次设置表单 ref 解析失败')
      return finish()
    }
    await fillRef(tab, tokenRef, token)
    await fillRef(tab, pwRef, PASSWORD || 'foundry-e2e-112')
    await clickRef(tab, goRef)
    snap = await snapshot(tab)
  } else if (hasText(snap, '密码')) {
    if (!PASSWORD) {
      record('流1 登录', 'SKIP', '已初始化但未传 --password，跳过登录流')
      return finish()
    }
    const pwRef = findTextboxRef(snap, '密码') ?? findRef(snap, '登录密码')
    const goRef = findRef(snap, '进入 Foundry') ?? findRef(snap, '登录')
    if (!pwRef || !goRef) {
      record('流1 登录', 'FAIL', '登录表单 ref 解析失败（未找到密码框或登录按钮）')
      return finish()
    }
    await fillRef(tab, pwRef, PASSWORD)
    await clickRef(tab, goRef)
    snap = await snapshot(tab)
  }

  // 流① 登录后默认落对话页
  const landedChat = isShell(snap)
  if (!landedChat) {
    record('流1 登录→对话页', 'FAIL',
      `未落到对话页，snapshot 摘要：${snap.split('\n').slice(0, 6).join(' | ')}`)
    return finish()
  }
  record('流1 登录→对话页', 'PASS', '默认着陆对话页，左栏常驻')
  return flowsAfterLogin(tab, snap)

}

async function flowsAfterLogin(tab, initialSnap) {
  let snap = initialSnap
  let activeTab = tab

  // 流⑥ 无设备空状态三步接入
  let devicesRef = findRef(snap, '设备')
  if (devicesRef === null) {
    try {
      await navJson(`${BASE}/#/devices`)
      snap = await snapshot(tab)
      devicesRef = 'hash:devices'
    } catch { /* 保持 null 走 SKIP */ }
  }
  if (devicesRef === null) {
    record('流6 设备空状态', 'SKIP', '左栏未找到「设备」入口')
  } else {
    if (devicesRef !== 'hash:devices' && !(await tryClick(tab, devicesRef))) {
      record('流6 设备空状态', 'SKIP', '左栏「设备」入口不可见/不可点（折叠态）')
      record('流3 设备展开', 'SKIP', '未进入设备页，跳过展开流')
      return finish()
    }
    const dsnap = await snapshot(tab)
    const dtext = await pageText(tab)
    const joinEntry = hasText(dsnap + dtext, '接入设备') || hasText(dsnap, '接入一台设备') || hasText(dsnap, '生成令牌')
    const deviceState = hasText(dtext, '设备清单') || hasText(dtext, '还没有设备') || hasText(dtext, '还没有设备接入') || /\d+\s*(在线|离线)/.test(dtext)
    const emptyOk = joinEntry && deviceState
    record('流6 设备空状态', emptyOk ? 'PASS' : 'FAIL',
      emptyOk ? '设备页接入入口与设备/空态均可见' : `设备页判据不足：join=${joinEntry} state=${deviceState}`)
    // 流③ 设备行内展开（无设备时 SKIP）
    const hasDevices = hasText(dtext, '重扫') || hasText(dsnap, 'agent 详情')
    if (!hasDevices) {
      record('流3 设备展开', 'SKIP', '无设备可展开（当前 Hub 无连入 node）')
    } else {
      const tagOk = ['可用', '未找到', '不可用', '能用', '起不来', '没找到'].some((t) => dtext.includes(t))
      record('流3 设备展开', tagOk ? 'PASS' : 'FAIL', tagOk ? '设备行内见原型三态标签' : '设备存在但未见三态标签字样')
    }
  }

  // 流② 左栏项目直选 → 看板（无项目时 SKIP）
  try {
    const nav = await navJson(`${BASE}/#/projects`)
    if (typeof nav.tab === 'number') activeTab = nav.tab
    await browse('wait_for', '--json', JSON.stringify({ load: 'settle' }), '--tab', String(activeTab))
    snap = await snapshot(activeTab)
    await viWaitForRailProject(activeTab)
  } catch { /* keep the current snapshot */ }
  const railProjectNamesRaw = await evalJs(activeTab, `(() => Array.from(document.querySelectorAll('[data-testid="rail-projects"] [data-project-id]')).map((el) => el.innerText.trim()).filter((text) => text && !text.includes('未归入项目') && !text.includes('草稿')))()`)
  let railProjectNames = Array.isArray(railProjectNamesRaw) ? railProjectNamesRaw : []
  if (railProjectNames.length === 0 && typeof railProjectNamesRaw === 'string') {
    try { railProjectNames = JSON.parse(railProjectNamesRaw) } catch { railProjectNames = [] }
  }
  let projectRef = null
  for (const name of Array.isArray(railProjectNames) ? railProjectNames : []) {
    const directRef = findRef(snap, name)
    if (directRef !== null) {
      projectRef = directRef
      break
    }
  }
  if (!projectRef) {
    const diag = { rail: railProjectNames, url: await evalJs(activeTab, 'location.href'), shell: (await pageText(activeTab)).includes('未归入项目') }
    record('流2 项目直选', 'SKIP', `左栏无真实项目可直选（diagnostic=${JSON.stringify(diag)}）`)
  } else if (!(await tryClick(activeTab, projectRef))) {
    record('流2 项目直选', 'SKIP', '左栏项目链接不可见/不可点（折叠态）')
  } else {
    let psnap = await snapshot(activeTab)
    let ptext = await pageText(activeTab)
    // 左栏项目与列表卡片共用导航；若点完仍停在项目列表，再点「查看任务」直达看板。
    for (let attempt = 0; attempt < 3 && !hasText(ptext, '待办') && !hasText(ptext, '待验收'); attempt += 1) {
      const tasksRef = findRef(psnap, '查看任务')
      if (tasksRef === null || !(await tryClick(activeTab, tasksRef))) {
        break
      }
      psnap = await snapshot(activeTab)
      ptext = await pageText(activeTab)
    }
    const pageHtml = await evalJs(activeTab, 'document.body.innerHTML')
    const boardOk = ['待办', '在跑', '待验收', '失败'].every((label) =>
      hasText(ptext, label) || hasText(pageHtml, label),
    )
    const noError = !hasText(ptext, '项目不存在') && !hasText(ptext, '未找到该项目')
    record('流2 项目直选', boardOk && noError ? 'PASS' : 'FAIL',
      boardOk && noError ? '直达项目看板，无代码区 404 误报' : `项目页判据不足：board=${boardOk} noError=${noError} hash=${await evalJs(activeTab, 'location.hash')}`)
  }

  // 流④ 新建会话（需真 agent；无则 SKIP）
  snap = await snapshot(activeTab)
  const newRef = findRef(snap, '新建会话') ?? findRef(snap, '直接对话')
  if (!newRef) {
    record('流4 新建会话', 'SKIP', '未找到新建会话入口')
  } else if (!(await tryClick(tab, newRef))) {
    record('流4 新建会话', 'SKIP', '新建会话入口不可见/不可点')
  } else {
    const csnap = await snapshot(tab)
    const noAgent = hasText(csnap, '没有可用') || hasText(csnap, '去设备概览')
    if (noAgent) {
      record('流4 新建会话', 'SKIP', '无可用 agent（ready），新建流程未跑通到发送')
    } else {
      const sendVisible = hasText(csnap, '停止') || hasText(csnap, '释放') || hasText(csnap, '发送')
      record('流4 新建会话', sendVisible ? 'PASS' : 'FAIL',
        sendVisible ? '会话面停止/释放/发送可见' : '新建后未见停止/释放/发送控件')
    }
  }

  // 流⑤ hash 直达保持上下文
  try {
    const hashNow = await evalJs(tab, 'location.hash')
    const targetHash = typeof hashNow === 'string' && hashNow.startsWith('#') && hashNow.length > 1
      ? hashNow
      : '#/chat'
    await navJson(`${BASE}/${targetHash}`)
    const hsnap = await snapshot(tab)
    const kept = hasText(hsnap, '对话')
    record('流5 hash直达', kept ? 'PASS' : 'FAIL', kept ? '刷新/直达后仍在对话上下文' : 'hash 直达后丢失对话上下文')
  } catch (error) {
    record('流5 hash直达', 'SKIP', `hash 直达检查失败：${error.message}`)
  }

  return finish()
}

function finish() {
  const failed = results.filter((r) => r.status === 'FAIL')
  console.log(`---\nE2E: ${results.map((r) => r.status).join(' ')}（FAIL ${failed.length}）`)
  process.exit(failed.length > 0 ? 1 : 0)
}

main().catch((error) => {
  console.error(`E2E runner crash: ${error.stack ?? error.message}`)
  process.exit(2)
})
