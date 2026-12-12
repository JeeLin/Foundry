# Stage 1 任务执行

Hub 只发送 ACP 帧，不 spawn agent 进程。node 维护 agent 子进程生命周期，所有指令经同一条已建立的 WebSocket 连接逐条写入。一次执行对应一个 `execution_id` 与一个 `session_id`（即 `task_id`）；node 侧的工作目录与 profile 骨架都由 `session_id` 驱动，而不是由 Hub 帧里的 `worktree_path` 命名。

## 帧类型与字段

| 方向 | 类型 | 关键字段 | 说明 |
| --- | --- | --- | --- |
| Hub → node | `TaskAssign` | `session_id`, `task_id`, `execution_id`, `agent_id`, `cwd`, `worktree_path`, `prompt`, `done_when_criteria`, `done_when_description` | `task_id` 与 `session_id` 相同。`done_when_criteria`、`done_when_description` 是机器可判定/人读的完成条件；`needs_human_acceptance` 不在此帧中。协议值均为 `TaskState` 六态之一。 |
| Hub → node | `Prompt` | `session_id`, `text` | 继续同一执行；日志不能把 `text` 写到 stdout。 |
| Hub → node | `Cancel` | `session_id`, `reason` | 请求中断当前执行。 |
| node → Hub | `TaskStateReport` | `session_id`, `execution_id`, `task_id`, `state`, `reason`, `output_json` | `state` 取 `vocabulary::TaskState` 六态；`reason` 是可读错误原因。 |
| node → Hub | `SessionState` | `session_id`, `state` | `state` 是 ACP 运行时态（`Idle`、`Running`、`Released`、`Failed`），只用于页面展示，**不是任务状态**，不写进任务或执行行。 |

## 调度与下发

Hub handler 先从 `session WHERE state IS NOT NULL` 找出待分配任务，按任务级 `allowed_node_ids` / `allowed_agent_ids` → 项目隔离（绑定存在）→ agent 能力/节点负载的顺序过滤（`crates/hub/src/scheduling.rs` 的 `filter_candidates` 不读 `has_code`，调度不设 `has_code` 闸门），选出候选 `(node_id, agent_id, cwd)`。候选的 `cwd` 是绑定 `root_path`；node 按 `session_id` 在其下创建 `<root_path>/.worktrees/fd-<session_id>`，Hub 帧中的 `worktree_path` 只是同一路径的副本，不作为目录命名依据。随后 Hub 写一条 queued execution，再向该节点的 live sender 发送 `TaskAssign`，发送成功后才把 `session` 状态改为 `queued`（`crates/hub/src/http.rs` 的 `assign_task` 顺序为 insert → send → update queued）；发送失败删除刚写入的 execution 并返回 `409`，不得留下已下发状态。旧 `task` 表不参与运行期状态。

`POST /api/tasks/{task_id}/retry` 只接受 failed 任务，且要求新候选的 `(node_id, agent_id, worktree_start)` 与上次 execution 至少一项不同；否则返回 `409`。重试沿用同一个 `session_id`，新 `execution_id` 不改变 worktree 目录名。

## node 侧执行上下文

1. 校验 `session_id`：非空、无父目录段、无反斜杠、非绝对路径、非 Windows 盘符；非法值直接失败，不触碰文件系统。
2. 以 `session_id` 解析 worktree：`cwd/.worktrees/fd-<session_id>`。`resolve_worktree` 用 `create_dir_all` 幂等创建：目录已存在（上次执行残留）时直接复用，不报错；仅越出绑定 `cwd`（含软链接逃逸）才拒绝，创建失败返回可读原因。
3. 在该 worktree 下写 `.foundry/profile.json` 骨架（`crates/node/src/task.rs` 的 `profile_skeleton`）：`{"session_id": "...", "agent_id": "...", "profile_id": null}`，三键不带 `fd_` 前缀，`profile_id` 固定为 `null`。物化终态由 `crates/node/src/materialize.rs` 的 `write_profile_json` 纯覆盖重写（旧骨架整体丢弃）：终态键为 `fd_profile_id` / `fd_session_id` / `fd_agent_id`，选档来自 `TaskAssignRequest.fd_profile_id`。
4. 启动 agent 子进程、发送 prompt，从 ACP 会话通知中累计文本；全程只把协议帧交给 agent，不提供 fs/terminal host capability，不读 agent 私有数据库，不回放历史消息。
5. 成功结束时上报 `TaskStateReport(state=review, output_json={"text": <agent 文本>, "source": "agent_message_chunk"})`；失败或中断时上报 `state=failed` 并附可读 `reason`（例如设备离线、agent 退出、协议超时、没有 worktree 权限、profile 写入失败），`output_json` 为空。无论成功失败，结束前都清理本次 worktree：`remove_dir_all(<cwd>/.worktrees/fd-<session_id>)`；清理失败会把待上报状态改为 failed。
6. `TaskRunner` 按 `execution_id` 缓存最近一次报告；报告发送失败或进程掉线时，Hub 保留已缓存的报告，不会凭空编造完成状态。

## Hub 状态落库

`TaskStateReport` 到达 Hub 后，ingress 校验 `session` 属于该连接的签名身份节点、`execution` 属于同一 `session_id` 且节点一致，然后依次调用 `update_execution_state`、`update_session_state`，两处都写入六态协议值。旧 `task` 表不参与运行期状态，不再写入。Hub 不会把 ACP 运行时态写成任务状态；`done` 只能来自报告，`failed` 任务在当前实现中是终态。

## 取消与重试

`Cancel` 帧的 `reason` 必须是可读文本，node 清理 worktree 并以 `failed` 回报。重试只创建新的 `execution_id`，目录名仍为 `fd-<session_id>`；若上一次目录因崩溃残留，`resolve_worktree` 的 `create_dir_all` 幂等复用该目录，`profile.json` 由物化纯覆盖，执行结束仍由 `cleanup` 清理残留目录，无需人工处理路径冲突。

## 安全与边界

- 所有 `session_id` 都先校验再用于路径拼接，避免目录穿越。
- `output_json` 只包含 ACP 文本摘要与其来源标识，不携带 agent 私有历史、工具调用或用户消息。
- prompt 与错误原因不写入 stdout 日志。
- 设备离线时不能伪造心跳或执行结果；旧任务不会被 Hub 自动置回 `pending`。
