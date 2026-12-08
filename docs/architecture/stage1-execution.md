# Stage 1 执行架构（session 驱动）

> 状态：本文按 v0.10.0 子任务 4 的已拍板设计更新。涉及尚未落地的代码行为统一写作「按 v0.10.0 设计，待实现确认」，不表示已经实现。
> 协议字段与帧名以 [stage1-protocol.md](stage1-protocol.md) 为准；本文只说明 node 侧本地执行边界，不另造协议。Hub 继续负责调度，API 与 Web 不参与这一条链路。

## 执行身份与边界

- 按 v0.10.0 设计，待实现确认：执行上下文由 `session_id` 驱动，不再由旧的 `execution_id` 或 `task_id` 生成目录。会话创建与任务执行合并为同一启动流程。
- node 从连接建立时的签名 hello 推导可信 `node_id`，不信任执行命令帧里的身份声明；Hub 不 spawn agent 进程，agent 生命周期仍由 node 管理。
- 项目绑定的 `root_path`（内部字段 `binding.cwd`）是唯一允许的目录根；执行命令携带的 `session_id`、`agent_id` 与 prompt 以协议定义为准。
- `execution_id` 只标识一次执行记录与状态上报；按 v0.10.0 设计，待实现确认：它不参与 worktree 命名。

## 启动链路

按 v0.10.0 设计，待实现确认，node 收到执行命令后的顺序是：

1. 取可信 `node_id` 与项目绑定得到的 `root_path`，解析本次会话的 `session_id`。
2. 生成并校验 worktree 路径 `<root_path>/.worktrees/fd-<session_id>`；目录不存在时创建。
3. 在该目录写入 `.foundry/profile.json` 骨架（见下文）。
4. 若会话已绑定环境档，由物化器在同一目录生成 `.foundry/skills/` 与 agent 声明的文件（见 [environment-profile.md](environment-profile.md)）；未绑定时只保留骨架。
5. 在该目录启动 ACP session 并发送 prompt。
6. 执行结束、关闭 ACP session 并完成上报后清理该 worktree，包括其中的物化产物。

会话是执行上下文的唯一归属：同一个 `session_id` 对应同一个隔离目录；重试产生新的 `session_id` 时，目录随之变化。不得再按 `task-1`、`execution-<id>` 等旧命名创建目录。

## worktree 生命周期

### 路径与隔离

- 按 v0.10.0 设计，待实现确认：目录名固定为 `fd-<session_id>`，完整路径为 `<root_path>/.worktrees/fd-<session_id>`。
- node 对 `root_path` 与 worktree 路径都做真实路径解析；解析后必须仍在 `root_path` 内，且 worktree 不能等于 `root_path` 本身。
- 以下输入在执行 agent 前被拒绝：任一路径含 `..` 段；绝对路径不在绑定 `root_path` 下；Windows 风格 `C:\outside`、`..\escape`；软链接解析后逃出 `root_path`。
- 本阶段的“worktree”只是目录隔离，不执行 git 命令、不改原仓库、不删除其他 worktree。

### 清理时机

按 v0.10.0 设计，待实现确认：

- 清理发生在 ACP session 关闭、执行结果已上报之后；成功与失败路径都要清理。
- 清理范围是本次会话的 `<root_path>/.worktrees/fd-<session_id>`，包括 `.foundry/`、`.foundry/skills/` 和按 `workspace_config` 放置的文件。
- 不删除 `root_path` 本身，也不删除其他会话的 worktree；WebSocket 连接不因目录清理而关闭。
- 会话结束后该 worktree 不应再存在；物化产物不得残留到下一次会话。

## `.foundry/profile.json` 骨架

按 v0.10.0 设计，待实现确认：node 在创建 worktree 后、启动 ACP 前写入最小骨架：

```json
{ "session_id": "<session_id>", "agent_id": "<agent_id>", "profile_id": null }
```

- 字段为 `session_id`、`agent_id` 与可选的 `profile_id`；未绑定环境档时 `profile_id` 为 `null`。
- 骨架只描述本次会话的执行归属，不写 credential、密钥或 token。
- 子任务 6 的物化流程会在同一文件中填入所选 `profile_id`；字段是否扩展以物化实现为准，但不得写入 secret。

## 权限与能力边界

- 权限确认仍由本机现有 session policy 处理，绝不经 Hub 中转；Hub 只接收最终状态与文本结果。
- 不给 agent 暴露 fs 或 terminal host capability；node 只提供被绑定的工作目录与 ACP prompt。
- 启动前动作白名单由 node 在启动 ACP 之前执行，不能交给 agent 自己跑；细节见 [environment-profile.md](environment-profile.md)。
- `done_when_criteria`、`done_when_description` 与 `needs_human_acceptance` 作为会话任务属性附加到 prompt。`needs_human_acceptance` 会标注“需人工验收”，node 不伪造机器判据。

## 产出与失败

- 成功报告只带文本摘要 JSON，例如 `{"text":"...","source":"agent_message_chunk"}`；不回放 ACP 私有历史、工具调用或用户消息。
- 路径越界、session start/prompt/finish 失败、JSON 序列化失败都会得到可读中文原因，state 为 `FAILED`，`output_json` 为空。
- prompt 失败后仍尝试关闭 session；关闭错误会合并进原因。
- 状态用 `Review` 表示 node 已产出文本但尚未机器判定完成；人工验收标志只作为提示。

## 幂等

按既有阶段 1 行为沿用：重复到达同一执行命令时，node 进程内回放上次报告，不重复启动 agent。按 v0.10.0 设计，待实现确认：缓存键、命令名与报告帧名以 [stage1-protocol.md](stage1-protocol.md) 为准；进程重启不保留该表，Hub 的持久化状态仍是最终真相。

## 实现后复核点

按 v0.10.0 设计，待实现确认，以下是实现完成后需要核对的事实：

- worktree 路径含 `session_id` 且使用 `fd-<session_id>` 命名；`crates/node/src/task.rs` 中旧的 `.worktrees` + `task-1` 夹具必须同步改名，改名后变红是预期变更。
- `.foundry/profile.json` 骨架字段为 `session_id`、`agent_id`、`profile_id`，空档时为 `null`。
- 会话结束时 worktree 与物化产物都不存在。
- 权限确认没有 Hub 中转路径；agent 没有获得 fs / terminal host capability。
- 100% 行覆盖。
