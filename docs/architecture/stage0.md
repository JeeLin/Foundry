# 阶段 0 技术方案 · 接入 + 对话

> 对应 `docs/ROADMAP.md` 阶段 0。本文只写「怎么做」，产品边界见 ROADMAP。
> 本方案基于 2026-11-26 的实测：ACP Rust schema crate v1、`nekocode/agent-team`、
> DSH 的 ACP 实现（`dsh --profile acp`）。

---

## 1. 技术选型

| 项 | 选型 | 依据 |
|---|---|---|
| ACP 类型与连接 | `agent-client-protocol-schema`（4.7k stars，v1，rust 1.88+） | 官方 Rust crate，协议升级跟着它走 |
| 后端 | Rust 单二进制 | 节点跑在/resources 有限的设备上 |
| 前端 | Vue 3 + Bun | — |
| 存储 | SQLite（WAL + busy_timeout） | — |

**我们只实现 ACP Client 侧**：agent 是 ACP Server。

---

## 2. crate 结构

```text
crates/
  acp/        ACP 类型投影 + Client trait 实现 + 子进程 JSON-RPC 连接
              ← 唯一允许 use agent-client-protocol-schema 的 crate
  protocol/   Hub ↔ node 线上协议（与 ACP 无关，只传事件与命令）
  node/       设备侧：agent 清单 / 扫描 / 探测 / 会话管理
  hub/        Hub 侧：SQLite / 设备管理 / 会话索引 / HTTP + 长连接
  cli/        fsnode 二进制
```

五个 crate。`acp` 单独成 crate 是因为它是**唯一会随协议升级而改的地方**，
把它关在盒子里，升级影响面可控。

---

## 3. ACP 类型投影原则

**我们的类型是 ACP 类型的直接投影，不另造语义。**

三条规则：

1. **字段名照抄**：ACP 叫 `stop_reason` 就叫 `stop_reason`，不翻译成 `finishReason`。
2. **枚举不重命名**：`ToolKind` 十个变体照搬，不折叠成「读/写/执行」。
3. **协议没给的字段我们自己加，带 `fd_` 前缀**：让读代码的人一眼分清「协议规定」与「我们扩展」。

阶段 0 的落地形状见 `crates/acp/src/lib.rs`：会话方法（`session/new`、`session/prompt`、`session/cancel`、`session/request_permission`）的参数/结果与 `SessionNotification` 更新均按上述原则投影；复杂嵌套载荷（内容块、`mcpServers`、权限选项等）保留为 `serde_json::Value`，`sessionUpdate` 未知变体原样保留，工具调用耗时使用 `fd_started_at`/`fd_finished_at` 扩展字段。通用 JSON-RPC 2.0 信封编解码（`encode_request_line`、`decode_response_with_id`）负责方法请求与响应校验，与 `initialize` 握手共用同一套错误模型。

```rust
pub struct ToolCall {
    // ACP 原生字段
    pub tool_call_id: ToolCallId,
    pub title: String,
    pub name: Option<String>,
    pub kind: ToolKind,
    pub status: ToolCallStatus,   // Pending / InProgress / Completed / Failed
    pub content: Vec<ToolCallContent>,
    pub locations: Vec<ToolCallLocation>,
    pub raw_input: Option<Value>,
    pub raw_output: Option<Value>,

    // 我们加的：ACP 无耗时字段
    pub fd_started_at: Timestamp,
    pub fd_finished_at: Option<Timestamp>,
    pub fd_origin: Origin,        // node / session / turn
}
```

### 3.1 事件流保留 ACP 的联合形状

`SessionEvent` 是 `SessionUpdate` 的镜像联合，不做折叠：

```
UserMessageChunk / AgentMessageChunk / AgentThoughtChunk
ToolCall / ToolCallUpdate
Plan / PlanUpdate / PlanRemoved
AvailableCommandsUpdate / CurrentModeUpdate / ConfigOptionUpdate
SessionInfoUpdate / UsageUpdate
```

- 未声明相应 client capability 的变体（`Notice` / `Compaction*` / `Subagent*` / `SessionMessage*`）
  **协议保证不会收到**，无需在代码里过滤。
- 前面不渲染的变体（如 `Plan*`）**仍入库**——它们是复盘材料。
- **`ToolCall` 与 `ToolCallUpdate` 在渲染层按 `tool_call_id` 聚合成卡片，数据层存原始事件流**。
  数据层不做合并，以保持 append-only。

### 3.2 消息 DTO 用 content blocks，不用 String

```rust
PromptRequest { session_id, prompt: Vec<ContentBlock> }
```

前后端消息 DTO 都必须是 `{ role, blocks: Vec<Block> }`。
ACP 基线要求 agent 支持 `text` 和 `resource_link`；压成 String 以后加图片/文件引用要重写整条链路。

### 3.3 会话导入：`session/list` → `session/resume`

实测 DSH：

- `session/list` ✅ 只返回 `{ sessionId, cwd }`，无标题、无时间、无消息数。带 `cwd` 可按工作区过滤。
- `session/load` ❌ DSH 返回 `-32601 Method not found`。
- `session/resume` ✅ 恢复持久化会话，返回该会话自己的 `configOptions`。
- **未验证**：resume 后是否真的记得上下文（本机缺 `DEEPSEEK_API_KEY`，LLM 调用在发请求前失败）。
  **需在配 key 的环境实机补验**；若不记得，则「导入会话」这个功能不成立。

阶段 0 的导入只做：**列出 id+cwd → 用户选 → resume 接上 → 不回放历史消息**。

**标题的来源区分**：

- **经 Foundry 发起的会话**：Hub 存标题（第一句话前 N 字）+ 创建时间，页面有标题。
- **agent 原生的历史会话**：裸 UUID，无描述。

### 3.4 能力探测：initialize 握手

```
启动配置约定的 bin + args → 2s 超时 initialize → 三态
  没找到 / 起不来（stderr 末几行）/ 能用
```

`agentCapabilities` 决定页面按钮：

- `sessionCapabilities.list && resume` → 显示「导入会话」
- `promptCapabilities.image: false` → 不显示图片上传
- 没有能力就不显示，不灰按钮、不弹提示

### 3.5 模型/提供商：阶段 0 只读

`session/new` / `session/resume` 返回的 `configOptions` 里带模型选择项。
阶段 0 **只读显示当前模型**，不做切换 UI。不维护我们自己的提供商清单。

---

## 4. 设备侧进程模型

```text
node 进程（一台设备一个）
 ├─ 心跳 / 控制连接 → Hub（主动外联）
 ├─ ACP 子进程 A（agent=dsh，会话 1）
 ├─ ACP 子进程 B（agent=opencode，会话 2）
 └─ 数据连接 → Hub（事件流）
```

- **Hub 不直接 spawn agent 进程**。Hub 只说「给这个会话开个 agent」，node 负责 spawn / 监控 / 回收。
- 状态外置到 Hub 的 SQLite：会话可能跨 Hub 重启、跨网络抖动，不能把生命周期绑在本机 socket 上。Hub 校验 node 归属后把 `SessionEvent` 追加进 `event` 表、把 `SessionState` 回写 `session.state`，作为唯一会话索引与增量事件源。

### 4.1 会话状态机

五个状态：`Running` / `Idle` / `WaitingPermission` / `Failed` / `Released`。
区分 `Running`（在跑）和 `WaitingPermission`（在等人）是关键——混在一起会误判为卡住。

落地标注（v0.7.0 子任务2）：node 侧 `SessionManager` 按 Hub 会话 id 维护状态，并以 Hub 会话 id 对应的单调 `seq` 上报 `SessionEvent`；`SessionState` 由 node 在本地状态迁移时生成，`WaitingPermission` 阶段仅由本机策略闭包应答 `request_permission`，不向 Hub 发任何与权限请求相关的帧。Hub 侧 session_id 与 agent 侧 ACP session_id 的映射只存在 node 内存中。

### 4.2 优雅关闭四步

```
cancel ACP session → SIGTERM → wait(3s) → 超时 SIGKILL → 清理
```

先 cancel 再 SIGTERM：agent 可能正在写文件，直接杀会留下半截状态。

### 4.3 权限确认

- 只在本机应答，**绝不经 Hub 中转**。
- 两档策略：**逐次确认** / **读类自动、写类确认**（按 `ToolKind`：`Read`/`Search`/`Think` 自动，
  `Edit`/`Delete`/`Execute`/`Move` 确认）。**没有「始终自动批准」这一档。**

### 4.4 不向 agent 提供 fs / terminal host capability

只实现两个 ACP client 回调：`session_notification` + `request_permission`。
Agent 自带文件操作和命令执行能力，我们只观测，不替它做——避免「文件是谁改的」责任不清。

落地标注（v0.7.0 子任务2）：`request_permission` 由构造 `SessionManager` 时注入的策略闭包在本机直接返回 ACP `result`，写入 agent 的 stdin；应答路径不接触 WebSocket / Hub，不产生 `SessionEvent` 或 `SessionState` 帧。策略可替换（允许 / 拒绝）且行为随策略变化，可证伪。`session_notification` 仅投影为 `SessionEvent` 上报，不声明 fs / terminal host capability。

---

## 5. ACP Client 侧方法覆盖（阶段 0）

| 方向 | 方法 | 阶段 0 |
|---|---|---|
| Client → Agent | `initialize` | ✅ 三态探测 + 能力协商 |
| | `session/new` | ✅ `SessionNewParams` / `SessionNewResult` 已投影 |
| | `session/prompt` | ✅ `SessionPromptParams` / `SessionPromptResult` 已投影 |
| | `session/cancel` | ✅ `SessionCancelParams`（notification，无响应）已投影 |
| | `session/list` | ✅ 若 agent 上报该能力 |
| | `session/resume` | ✅ 若 agent 上报该能力 |
| | `session/close` | ✅ 若 agent 上报该能力 |
| | `session/load` | ⬜ DSH 不支持；后续 agent 支持时再加 |
| | `providers/list|set|disable` | ⬜ 阶段 0 只读 `configOptions` |
| Agent → Client | `session_notification` | ✅ `SessionNotification` / `SessionEventKind` 已投影（文本块 / 工具调用 / 未知保留） |
| | `session/request_permission` | ✅ 本机应答；`RequestPermissionParams` / `RequestPermissionResult` 已投影 |
| | `fs/*` `terminal/*` | ❌ 不声明，不实现 |

---

## 6. agent 支持清单

编译进二进制，随版本发布，不联网、不自动更新、不代装、不升级。

每项三字段：

```text
detect  = { bin, version_flag }   怎么找
launch  = { bin, args }           怎么起 ACP（args 是数组，ACP 入口是它的一部分）
note    = String                  人话备注，失败时显示
```

首批：`dsh`（`dsh --profile acp`）→ `opencode`（`opencode acp`）→ `gemini`（`--acp`）。
`claude-acp` 最后接，作为抽象压力测试。

发现方式：设备连上时扫一次 + 页面「重新扫描」按钮 + 用户手工指定 bin。
参数会变（`--experimental-acp` → `--acp`），失败提示要写明「可能参数已变」。

---

## 7. Hub ↔ node 线上协议

**目标**：五个 crate 能照此并行开工。这里只定阶段 0 的形状，不写具体帧编码。

### 7.1 连接分层

| 通道 | 用途 | 断线影响 |
|---|---|---|
| 控制 | 心跳、设备/agent 状态、命令 | 断开即判离线 |
| 数据 | 会话事件流（`seq` 递增） | 断开不判离线，重连按 `seq` 续 |
| 批量 | 大 payload（预留，阶段 0 不用） | 断开不判离线，不阻塞控制与数据 |

- 三条是**行为契约**，物理上可以是同一条 WebSocket 的多路复用，也可以分开。阶段 0 实现选一条，但代码里不许让它影响行为契约。
- 通道键：`(node_id, channel_id)`。心跳只在控制通道。

### 7.2 帧形状

Hub → node：命令帧 `CommandEnvelope { node_id, command, payload }`。
node → Hub：事件帧 `EventEnvelope { node_id, channel, seq?, payload }`。

会话命令帧（`Command` 枚举内部标签 `command`，snake_case；`?` 表示可选）：

- Hub → node：`SessionNew { session_id, agent_bin, cwd }`
- Hub → node：`SessionPrompt { session_id, text }`
- Hub → node：`SessionCancel { session_id }`
- Hub → node：`SessionClose { session_id }`
- node → Hub：`SessionEvent { session_id, seq, kind, payload_json, fd_started_at?, fd_finished_at? }`
- node → Hub：`SessionState { session_id, state }`

- `payload` 是 ACP 类型的直接投影（见 §3），**不包第二层自造语义**。
- 事件帧带单调 `seq`；命令帧不带（命令是请求/响应，有序由调用方负责）。
- 断线重连：node 上报 `last_seen_seq`，Hub 从 SQLite 补发缺口，前端按 `seq` 去重。
- Hub 侧会话索引与落库职责：`SessionEvent` 只追加不修改，`event_seq` 由 SQLite 生成为全局单调游标；`after=N` 返回 `event_seq > N` 的增量。Hub 只接受与该会话 `node_id` 一致的上报，否则拒绝；`SessionState` 可重复回放，以最后一次上报覆盖 `session.state`。

### 7.3 心跳字段

```text
heartbeat { node_id, timestamp, node_version, capabilities[], load, sessions[] }
```

- 心跳只在控制通道
- 数据 / 批量断开不判离线
- 能力上报走心跳（不是版本号猜协议功能）

### 7.4 握手与鉴权

- node 主动外联，Hub 无入站端口
- 设备密钥对本地生成，Hub 只存指纹
- `hello` 里报 `node_id + fingerprint + capabilities`，Hub 校验指纹后建立通道
- join token 只管首次准入：库里只存 sha256、一次性消费；设备后续身份始终靠本地 ed25519 密钥对与指纹，不靠 token
- 未知消息类型直接忽略、不崩

---

## 8. SQLite 表结构（阶段 0）

只列阶段 0 用到的表。四张表，状态外置。

```text
device(node_id PK, fingerprint, status, last_heartbeat, meta_json, created_at)

agent_scan(scan_id PK, node_id, agent_id, state, capabilities_json,
           note, detected_bin, is_custom, scanned_at)

session(session_id PK, node_id, agent_id, origin, title, cwd,
        state, created_at, last_seq)
  -- origin: fd_created | agent_native

event(event_seq PK AUTOINCREMENT, session_id, node_id,
      kind, payload_json, fd_started_at, fd_finished_at)
  -- append-only；event_seq 全局单调，重连靠它续
```

规则：

- `event` 只追加不修改，key 全局单调
- `session.last_seq` 是冗余字段，加速「从哪续」；更新它时事件已落库
- `title` 只在 `origin=fd_created` 时有值（第一句前 N 字），agent 原生会话是裸 UUID
- 会话状态五态：`Running / Idle / WaitingPermission / Failed / Released`

---

## 9. 用户登录（单用户最小形态）

登录 ≠ 多用户。单用户实例也要登录——Hub 上挂着设备指纹、API key、会话记录。

- 首次启动：`AuthState::open` 生成 setup token → 写入数据目录的 `setup-token.txt`（0600）
  → 日志两行（文件路径 + token）→ 设密码；`setup` 成功后立即删除文件
- 未初始化且 `setup-token.txt` 被删时重新生成新 token 并重写文件（0600），旧 token 失效；
  已有文件时不重写，已初始化时不再生成
- 撤销 join token 不踢已在线设备，只影响后续 `Join`
- 之后：密码登录 → HttpOnly + SameSite cookie
- 设备首次接入用一次性 join token（只存 sha256、用后即废）；它不是设备身份，后续握手与心跳仍由 ed25519 密钥对签名
- 支持：改密码 / 登出 / 会话有效期
- 不做：注册、邀请、多账号、RBAC、找回（忘了删文件重置）
- **两套身份互不签发**：Web 用户 = 密码 + cookie；node = 本地密钥对 + 指纹

---

## 10. 前端与页面

- 页面清单（5 页）：登录 / 设备列表 / agent 页 / 会话列表 / 对话页
- 数据契约（历史/增量边界、ToolCall 聚合、状态机、侧栏本地存储）
  见 `docs/architecture/stage0-frontend.md`
- 设计语言与组件样式另立文档（待做）：`docs/architecture/design-language.md`

---

## 11. 验收条件补充

- 导入会话的「resume 后是否记得上下文」**暂不列入验收，标为待补验**：
  本机缺 `DEEPSEEK_API_KEY`，LLM 调用在发请求前失败；这是环境问题，不是代码问题。
- 阶段 0 验收仍为：真实设备上选 agent → 发一句话 → 收到回复 → 轨迹里看到调用。
