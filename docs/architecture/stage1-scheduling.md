# 阶段 1 调度

调度器只决定“这条任务现在该发给哪个设备上的哪个 agent”，不 spawn 进程、不改任务状态、不发送任何帧。Hub handler 拿到调度结果后才写 execution、建立 WebSocket 发送，并写入 `session` 的任务态；node 上报的 `TaskStateReport` 则由 ingress 同时写入 `execution` 与 `session` 两处。旧 `task` 表不参与运行期状态。

## 输入与输出

- `filter_candidates(task, devices, bindings, now)` 的四个参数分别是任务行、设备及其 agent 扫描快照、该项目当前绑定、Hub 当前时间。函数不访问存储、不读时钟、不碰网络。
- `devices` 参数是 `DeviceSnapshot`，把 `storage::Device` 和“来自该设备的 agent scan”绑在一起，避免一个设备的 ACP 能力被错误地算到另一个设备头上。
- 成功时返回排序后的 `Vec<Candidate>`；失败时只有 `ScheduleError::NoCandidate { reasons }`，HTTP 层映射为 409 并把中文原因直接放进 `error` 字段。
- `Candidate` 携带 `node_id`、`agent_id`、`worktree_start`（即绑定 `cwd`）、`load_avg` 和绑定行本身；`worktree_start` 是重试比较的第三个维度，节点按 `session_id` 在该根目录下创建 `<root_path>/.worktrees/fd-<session_id>`，帧里的 `worktree_path` 不作为目录命名来源。

## 候选来源与状态口径

- 候选行来自 `storage.list_sessions_by_state`：SQL 为 `SELECT ... FROM session WHERE state IS NOT NULL AND state IN (...)`。普通对话的 `state` 是 SQL `NULL`，永远不会成为调度候选；只有带任务六态之一的 `session` 行参与调度。
- `Session.state` 是可空字段，旧运行时态 `Idle` 已在迁移中改写为 `NULL`；任务态是 `protocol::vocabulary::TaskState` 的小写协议值（`pending`/`queued`/`running`/`review`/`done`/`failed`），不是 ACP 运行时态。`task_assign` 参数与 `task_state_report` 都使用这套协议值。

## 固定过滤顺序

过滤顺序不可调换，也不允许“为了有候选”降级：

1. **任务级白名单**：`allowed_node_ids` 与 `allowed_agent_ids` 必须是可解析的非空 JSON 字符串数组。空数组表示显式关闭该维度，结论是 `NoCandidate`，不是“放开限制”。白名单外的设备/agent 直接淘汰。
2. **项目绑定与隔离**：只用 `(task.project_id, device.node_id)` 命中的绑定；其他项目的绑定即使指向同一节点或同一目录也不能复用。绑定缺失时停下说明。
3. **能力/负载**：设备必须在线（状态为 online 且心跳在三个心跳间隔内、不是未来时间）；设备必须报告有效 `load_avg`；agent 必须处于 ready 且 capabilities 含 `acp`。无 ACP 的 agent 不接入、不自造适配器；负载缺失不编造数字。

任一阶段后没有候选就立即返回该阶段收集的中文原因，不再进入下一阶段。全部通过后调用 `rank_candidates`。

## 排序规则

- 只按 `load_avg` 升序排序，负载低的设备优先；取值由 `Heartbeat::load_metrics()` 校验，缺失或越界都是 `None`，不会伪造。
- `load_avg` 相等时按 `node_id` 字典序升序；两者都相等时用稳定排序保留输入顺序。
- 不做加权综合评分，不把内存空闲率、CPU 使用率或 agent 数量折算进同一个分数；那些信号可以继续在 UI 中展示。

## 可读原因

| 场景 | `error` 中文说明 |
| --- | --- |
| 任务设备白名单为空 | 任务没有可执行的设备白名单 |
| 任务 agent 白名单为空 | 任务没有可执行的 agent 白名单 |
| 白名单 JSON 非法 | 任务设备白名单格式错误 / 任务 agent 白名单格式错误 |
| 白名单中没有任何设备 | 任务设备白名单中的设备不存在：…… |
| 未绑定 | 设备 `<node_id>` 未绑定到项目 `<project_id>` |
| 设备离线 | 设备 `<node_id>` 不在线 |
| 负载缺失 | 设备 `<node_id>` 未报告有效负载 |
| agent 不存在 | 设备 `<node_id>` 上没有 agent `<agent_id>` |
| agent 未就绪 | 设备 `<node_id>` 上的 agent `<agent_id>` 未就绪 |
| agent 无 ACP | 设备 `<node_id>` 上的 agent `<agent_id>` 不支持 ACP |
| 重试条件未变 | 重试必须更换设备、agent 或工作区根目录 |
| 无执行历史 | 找不到上次执行记录，不能判断重试条件 |
| 排序结果为空 | 没有满足全部硬过滤条件的执行候选 |

## assign 与 retry

- `POST /api/tasks/{task_id}/assign` 只接受 pending 任务，调度取第一名；无候选返回 409。执行行先写入，帧发送失败则删除执行行，避免幽灵任务。
- `POST /api/tasks/{task_id}/retry` 只接受 failed 任务。用 `retry_is_distinct(previous, next)` 比较三元组 `(node_id, agent_id, worktree_start)`；三者完全相同则拒绝，不允许“原地重试”。三个字段任一不同才创建新 execution 并下发。
- 两个接口都不新增路由，也不绕过同一套调度过滤；live sender 不存在时仍返回“目标设备不在线，任务未下发”。
- 重试沿用同一个 `task_id`（即会话 id）；新的 `execution_id` 不改变 worktree 目录名，node 仍按 `session_id` 解析 `fd-<session_id>` 目录。

## 状态上报的两处写入

`TaskStateReport` 先校验 `session` 属于该连接的签名身份节点、`execution` 属于同一 `session_id` 且节点一致，随后依次调用 `update_execution_state`、`update_session_state`。状态取自 `TaskStateReportPacket.state`（`vocabulary::TaskState`），不再是 ACP 运行时态；Hub 会同时更新 execution 与 session，旧 `task` 表不参与运行期状态，不再写入。

## 心跳负载的来源

心跳把负载对象写入设备 `meta_json` 的 `load` 字段；Hub 写入时按协议键把有效比例重新并入同一对象。调度读取时复用 `Heartbeat::load_metrics()` 的校验规则，因此同一份“什么是有效负载”的认知在写端和读端不会漂移。
