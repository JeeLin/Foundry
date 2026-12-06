# Stage 1 任务执行架构

本文只描述 node 侧 `Command::TaskAssign` 的本地执行边界。Hub 继续负责调度，API 与 Web 不参与这一条链路。

## 执行链路

1. Hub 在已有的 node WebSocket 上发送 `TaskAssign`，其中包含 `cwd`、`worktree_path`、agent id 与 prompt。
2. node 从连接建立时的签名 hello 推导可信 `node_id`，不信任任务帧里的身份声明。
3. `TaskRunner` 校验路径，在 `cwd` 内创建或复用 worktree 目录，然后用现有 `SessionManager` 在该目录开启 ACP session。
4. prompt 收集 agent 的文本产出，node 编码 `TaskStateReport` 并通过同一条 WebSocket 回送。
5. 会话关闭，但原仓库目录与其他 worktree 一直保留；本阶段不执行 git 命令、不做清理。

## worktree 生命周期

- `worktree_path` 可以是绑定 `cwd` 下的相对路径，也可以是位于 `cwd` 内的绝对路径。
- 目录不存在时用 `create_dir_all` 创建；已存在则复用，不覆盖原有内容。
- node 对 `cwd` 与 `worktree_path` 都做真实路径解析；解析后必须仍在 `cwd` 内，且 worktree 不能等于 `cwd` 本身。
- 不删除原仓库，不删除旧 worktree，不运行任何 git 命令。这里的“worktree”只是本阶段的目录隔离。

### 越界拒绝

以下输入在执行 agent 前被拒绝：

- 任一路径含 `..` 段；
- 绝对路径不在绑定 `cwd` 下；
- Windows 风格 `C:\outside`、`..\escape`；
- 软链接解析后逃出 `cwd`；
- `worktree_path` 解析为 `cwd` 本身。

拒绝会生成 `state=FAILED`、中文 `reason`、无 `output_json` 的报告；不会杀掉 WebSocket 会话，也不会传播成进程错误。

## 权限与能力边界

- 权限确认仍由本机现有 session policy 处理，绝不经 Hub 中转。
- 不给 agent 暴露 fs 或 terminal host capability；node 只提供被绑定的工作目录与 ACP prompt。
- `done_when_criteria`、`done_when_description` 与 `needs_human_acceptance` 只附加到 prompt 作为描述。`needs_human_acceptance` 会标注“需人工验收”，node 不伪造机器判据。

## 产出与失败

- 成功报告只带文本摘要 JSON，例如 `{"text":"...","source":"agent_message_chunk"}`；不回放 ACP 私有历史、工具调用或用户消息。
- 路径越界、session start/prompt/finish 失败、JSON 序列化失败都会得到可读中文原因，state 为 `FAILED`，`output_json` 为空。
- prompt 失败后仍尝试关闭 session；关闭错误会合并进原因。
- 状态用 `Review` 表示 node 已产出文本但尚未机器判定完成；人工验收标志只作为提示。

## 幂等

`TaskRunner` 在 node 进程内维护 `execution_id -> TaskStateReportPacket` 的小型 HashMap。重复到达同一 `execution_id` 时直接回放上次 report，不再调用 executor，保证 agent 不会因 Hub 重发而被重复启动。进程重启不保留该表；Hub 的持久化状态仍是最终真相。

## 测试边界

- 单元测试使用确定性 fake executor，验证路径校验、目录复用、成功字段、失败原因、重复执行幂等与 WS report 帧。
- fake executor 不 spawn 真实 agent，也不触发嵌套 cargo；生产 `SessionTaskExecutor` 才委托真实 `SessionManager`。
- 定向 WS 测试复用 `ack_pair()`  duplex WebSocket helper，确认 TaskAssign 会收到 TaskStateReport，越界输入返回可读 FAILED 且会话不中断。
