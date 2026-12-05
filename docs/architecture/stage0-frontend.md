# 阶段 0 前端设计（页面 + 数据契约）

> 不是 DSH 插件页面。这是 Foundry 自己的 Web 前端。
> 产品边界见 `docs/ROADMAP.md`，后端机制见 `docs/architecture/stage0.md`。
>
> **视觉效果不是本文重点。** 本文定义页面职责、信息结构、状态与数据契约。
> 设计语言与组件样式需另立 `docs/architecture/design-language.md`（下一轮单独做），
> 本轮只把「要做页面设计这件事」登记为硬前置，不动手。

---

## 1. 数据契约（所有页面的地基）

### 1.1 历史 / 增量边界

- 对话页：**HTTP 拉历史 + HTTP 轮询增量（`after=seq`）**。
- 历史与增量走同一个请求：`GET /api/sessions/{id}/events?after={seq}`。
  - `after=0` = 从第一条开始
  - 增量：约 800ms 轮询 `after=last_seen_seq`，只取 `seq > last_seen_seq` 的事件
  - 轮询复用登录 cookie（`require_session`）；Hub 的 `/ws` 是设备节点专用，不承载 Web 会话事件
  - 切换会话、登出或卸载页面即停止轮询；结果按 `seq` 去重，单调追加，不因 seq 回归重渲染
- 页面只认 `seq`（单调递增），不认时间。时间只用来显示。
- 服务端保证：一条事件一旦分配 `seq`，顺序不再变；重连靠 `seq` 续，不靠时间戳。

### 1.2 ToolCall 聚合键

- 数据层：append-only 原始事件流（`ToolCall` + `ToolCallUpdate` 各存一条）。
- 渲染层：按 `tool_call_id` 聚合成一张卡片。
- 状态机（只前进，不回退）：
  `pending → in_progress → (completed | failed)`
- 卡片展示五件事：**工具名 / 输入 / 输出 / 耗时 / 成败**。缺一不可。
  ACP 原生没有耗时字段；`fd_started_at` / `fd_finished_at` 由我们加，前端不自己计时。

### 1.3 前端数据形状

- 消息 DTO 从第一天就是 `Vec<ContentBlock>`，不压成 String。
- 事件种类保留 ACP 联合形状，前端按 kind 分派渲染器；未知 kind 显示为「未渲染事件（类型）」，
  **不猜测、不丢弃**。

### 1.4 会话状态机（页面据此显示）

`Running / Idle / WaitingPermission / Failed / Released`
五态来自 node 上报，前端不自行推断。

### 1.5 侧栏收起状态

存前端本地（localStorage），**不入库**。页面刷新保留当前设备的收起状态。

---

## 2. 页面清单（阶段 0 共 4 个场景页 + 登录面）

侧栏按场景组织，分两组：

- **上组（做事）**：对话 / agent
- **下组（管理，钉在底部）**：设备 / 接入设备 + 主题切换

「会话列表」「agent 列表」**不是独立页面**：前者是对话页侧栏里的选择器，
后者是 agent 页与设备行展开后的结果。登录面不是场景页，是未认证时的唯一入口。

键盘：`g d` 设备 / `g c` 对话 / `g a` agent / `g j` 接入设备 / `?` 快捷键面板 / `Esc` 关闭面板。
序列 1s 内有效，输入框、`textarea`、`contenteditable` 里不触发，带 Ctrl/Cmd/Alt 不触发。

### 2.1 登录页

**职责**：单用户实例的入口。登录 ≠ 多用户。

- 首次启动：setup token（控制台或 0600 文件）→ 设置密码
- 之后：密码登录 → HttpOnly + SameSite cookie
- 支持：改密码 / 登出 / 会话有效期
- 不做：注册、邀请、多账号、RBAC、找回（忘了就删文件重置）
- Web 用户密码与 node 设备密钥对是两套身份，**互不签发**

### 2.2 设备列表 / 设备页

**职责**：看到哪些设备在线、上面有什么 agent。

- **v0.6.0 起，接入不再挂在设备页上**：它有自己的场景页（侧栏底部「接入设备」，快捷键 `g j`），见 2.6。设备页只留设备与 agent
- 两条命令分别是 `fdnode join --hub <hubUrl> --token <token>` 与 `fdnode`，每条右侧有「复制」按钮
- `hubUrl` 由当前页面 origin 推导：`window.location.protocol === 'https:' ? 'wss' : 'ws'` + `window.location.host`，不写死端口
- 「生成令牌」调用 `POST /api/tokens`；明文 token 只在该次响应出现一次，页面用 `role="status"` 显示「令牌已生成，只显示这一次」，随后只展示 token_id 前 8 位、创建时间与「撤销」按钮
- 列表用 `used_at === null` 统计「未使用 N 个」；「撤销」调用 `DELETE /api/tokens/{token_id}`，生成/撤销后重新读取列表；401 一律回登录页
- 命令复制依赖 `navigator.clipboard.writeText`，失败显示「复制失败，请手动选中」；加载中、空列表和错误各有独立分支，错误提供「重试」
- 令牌只在接入页读取：`navigate('join')` 时重新拉一次列表；切回设备页不再重复请求（v0.6.0 之前设备页也会拉）
- 撤销要二次确认：第一次点「撤销」只把该行切到确认态（「确定撤销」/「取消」），取消不调接口
- 每台一行：在线状态 / agent 数量 / 最后心跳时间
- 设备详情页：扫描结果（每个 agent 三态 + 能力标签）
- 按钮：重新扫描

**v0.6.0 已落地的结构**：

- `packages/web/src/components/DeviceOverview.vue` 是设备页容器，内部仍用 `DeviceTable.vue` 渲染表格（表格只有一份实现），展开行下方多一条 agent 条带：每个 agent 一个按钮（状态点 + agent_id + 状态文字），点进详情
- `packages/web/src/components/AgentDetail.vue` 是 agent 详情页：`归属设备 / 状态 / 检测到的 bin / 来源（手填 bin 或自动扫描）/ 能力 / 备注 / 扫描时间` 七项事实表 + 一个「指定 bin」输入框和「重新扫描」按钮 + 「返回设备概览」
- 详情页的重扫回调按 `node_id` 定位设备，不按 `scan_id`：重扫会换新的 `scan_id`，详情页从重扫后的列表里按 `node_id + agent_id` 重新取行，取不到就保留当前快照（agent 从扫描结果里消失时不能把页面变空）
- 空值一律显示 `—`，不显示 `undefined`；状态始终是「颜色 + 文字」双通道

### 2.3 agent 页

**职责**：管理这台设备上的 agent。

三态：

| 状态 | 含义 | 页面表达 |
|---|---|---|
| 没找到 | 扫描不到对应 bin | 不显示该 agent 条目，或显示为「未安装」仅在扫描结果说明 |
| 起不来 | bin 找到了但 initialize 失败 | 显示 stderr 末几行 + note（参数可能已变） |
| 能用 | initialize 成功，能力已探测 | 显示能力标签（list/resume/image…） |

- 手工指定 bin：用户自填路径，标记「自定义」，加完立刻握手验证，不通过不保存为可用
- 全量 agent 页（`AgentTable.vue` 在 `所有设备` 作用域下）每行带一个「重扫」按钮：重扫的目标设备取该行的 `node_id`，不取作用域标签 `所有设备`（那不是设备）；顶部工具栏的重扫才是「对当前作用域」重扫
- 不支持 ACP 的 agent 不出现在支持清单里
- 参数失败提示必须写「可能参数已变」，不写「安装失败」

### 2.4 会话列表（对话页的选择器，不是独立页面）

**职责**：找到可以接着聊的会话。

分两组：

1. **Foundry 发起的**：有标题（第一句前 N 字）+ 创建时间
2. **agent 原生的**：裸 UUID（无标题、无时间、无消息数）

- **v0.7.0 起**：侧栏会话数据来自 `GET /api/sessions`，每条渲染 `agent_id @ node_id`；
  点击后 `GET /api/sessions/{id}/events?after=0` 拉历史并开始按 `after` 轮询增量
- 会话创建走 `POST /api/sessions`（`agent_id` + `cwd`），成功后刷新列表并打开新会话
- 每条可「导入并继续」（需要 agent 上报 `sessionCapabilities.list && resume`）
- 没有该能力 → 整组不显示（能力降级，不是灰按钮）

### 2.5 对话页

**职责**：跟 agent 对话，看清它做了什么。

四块：

1. **会话头**：device · agent · worktree · 时长 · [停止] [释放]
2. **事件流主体**：
   - 你发的 / 思考 / 工具调用 / 回复
   - 工具调用卡片：工具名+输入+输出+耗时+成败
   - 轮次结束统计
3. **侧栏（可收起）**：改动文件 + diff、git diff、权限请求
4. **输入框**：受 `promptCapabilities` 约束

规则：

- 页面每个按钮都要有 agent 上报的 capability 作依据；缺则不显示，不灰按钮、不弹提示
- 权限请求只在本机应答，**不经 Hub 中转**；页面只展示当前挂起的请求，不提供「远程批准」
- 明确不做：进度百分比、打字机效果、气泡/头像、多会话并列、猜测 agent 在想什么

**v0.6.0 已落地的部分**（`packages/web/src/components/ConversationWorkspace.vue` + `ToolCallCard.vue`）：

- 事件流与工具卡片先落地：无会话时渲染 `[data-state="no-session"]` 引导去设备概览，
  **不渲染输入区**；有会话时按 `loading` / `error`（带重试）/ `empty-events` / 事件流四态互斥渲染。
- 工具卡片五要素齐备（工具名 / 输入 / 输出 / 耗时 / 成败）；耗时只由后端
  `fd_started_at` / `fd_finished_at` 相减得到，任一缺失或为负（时钟漂移）显示 `—`，
  **前端不自己计时**，也不编一个 0。
- 未知 `kind` 渲染为「未渲染事件（{kind}）」并保留 `data-kind`，不丢弃、不猜测。
- 输入区：`Enter` 发送、`Shift+Enter` 换行、IME 组字期间不拦 `Enter`；只在 `sendable=true` 且
  草稿非空时启用发送；发送失败保留草稿并给出可读错误。
- **v0.7.0 起真正发送已接通**：`POST /api/sessions/{id}/prompt` 发送文本，`POST /api/sessions/{id}/cancel`
  停止当前轮次；事件流按 `seq` 单调追加。无会话时仍不渲染输入区，只保留去设备概览的引导。
  会话头只显示 `agent @ device` 标签，时长与工作区状态待会话运行面落地。

### 2.6 接入设备页

**职责**：把一台新设备接进来。这是唯一显示令牌明文的页面。

- 侧栏底部「接入设备」，快捷键 `g j`；`packages/web/src/components/JoinDevicePage.vue`
- 两步式：第一步 `fdnode join --hub <hubUrl> --token <token>`，第二步之后直接 `fdnode`；两条都有「复制」，成功后该条下方出现「已复制」
- `hubUrl` 仍由页面 origin 推导，命令文本是**派生**的：换 host 断言命令文本随之改变，不缓存、不写死
- 一次性语义：明文只来自 `POST /api/tokens` 的那次响应，靠 `feedback` prop 传给本页；刷新页面或重新进入后 `feedback` 为空，命令回落到 `<token>` 占位
- 撤销二次确认：点「撤销」把该行切成确认态，「确定撤销」才发 `DELETE /api/tokens/{token_id}`，「取消」不发请求
- 外部访问告警在本页重复一次（`externalAccess`）：令牌就在这里显示，告警放在别处等于没有
- 密钥说明写在同一页：设备密钥在设备本地生成、Hub 只存指纹、令牌只用于首次准入

---

## 3. 页面之间的流转

```text
登录 → 设备列表 → 设备详情(agent 页)
                    ↓
                会话列表 → 对话页
```

- 登录页是唯一入口；未登录访问其它页跳登录
- 设备页选一台 → agent 页显示扫描结果
- agent 页选一个「能用」的 → 新会话进对话页；有历史会话的进会话列表
- 对话页顶部可用 agent + `cwd` 新建会话 → 打开新会话
- 会话列表点已有会话 → 对话页（HTTP 拉历史并轮询增量）

---

## 4. 本文确定的事 / 没做的事

**确定**：
- 四页职责与信息结构
- 历史/增量边界（HTTP 拉历史 + HTTP 轮询增量，`after=seq`）
- ToolCall 聚合键与状态机
- 会话状态五态
- 侧栏本地存储
- 登录方案（密码 + cookie，单用户）

**没做（下一轮单独做）**：
- 设计语言（颜色、字体、间距、层级、暗色主题 token）
- 组件样式（按钮、输入、卡片、表格、标签、状态点、侧栏、事件流）
- 原型页面 HTML

这三项目前**不写**，跟前面其他工作一起落成文件是本次的重心；等页面职责定稿后再单独做设计语言，避免「先画后定边界」。
