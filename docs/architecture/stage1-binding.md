# 阶段 1：设备绑定与形态变更

本文补足 [stage1-api.md](stage1-api.md) 中没有覆盖的项目级设备绑定与形态迁移规则。所有端点仍遵循统一前提：登录 cookie、未知项目返回 `404`、归档或非法状态项目返回 `409`、内部锁失败返回 `500 {"error":"state lock poisoned"}`。

## 绑定键与固定目录

绑定的唯一键是 `(project_id, node_id)`。每个项目与设备只允许一个固定根目录 `root_path`；调度器读取该目录作为任务 `cwd`，node 在其下按 `execution_id` 建立隔离 worktree（目录名 `.worktrees/<execution_id>`）。同一执行不会覆盖根目录，重试产生新的 execution 与新的 worktree。

- `node_id` 不取自请求信任链以外的地方：请求中的节点必须在设备表里存在，且心跳在在线阈值内；离线设备返回 `409`，未知设备返回 `404`。
- `root_path` 与 `node_id` 会先 `trim`；空白值分别返回 `400`。
- 已存在绑定且目录相同：请求幂等，返回 `200` 与既有绑定。
- 已存在绑定但目录不同：返回 `409`，不修改既有绑定。目录一旦绑定即视为不可变，避免运行中的任务找不到原 worktree 基线。
- 不同项目可分别绑定同一设备到不同目录；`node_id` 不能跨项目复用既有绑定记录。

存储层 `binding` 表的 `UNIQUE(project_id, node_id)` 是最后一道防线；HTTP 层先给出可读的幂等/冲突语义，不把唯一键错误泄漏为 500。

## 端点

### `GET /api/projects/:project_id/bindings`

返回该项目的全部绑定：

```json
{
  "bindings": [
    {
      "binding_id": "binding-...",
      "project_id": "project-...",
      "node_id": "node-1",
      "root_path": "/srv/atlas",
      "created_at": 1700000000000
    }
  ]
}
```

存储字段名为 `cwd`，对外字段名为 `root_path`，避免把内部实现细节暴露给页面。

### `POST /api/projects/:project_id/bindings`

请求体：

```json
{ "node_id": "node-1", "root_path": "/srv/atlas" }
```

成功返回单条 `BindingPayload`（`200`，创建与幂等重复均如此）。主要失败码：

| 状态码 | `error` | 含义 |
| --- | --- | --- |
| `400` | `设备 node_id 不能为空` / `固定根目录不能为空` | 请求字段缺失或空白 |
| `404` | `项目不存在` / `设备不存在` | 项目或设备不存在 |
| `409` | `项目已归档，不能继续写入` / `项目状态无效` | 项目不可写 |
| `409` | `目标设备不在线，不能绑定` | 设备心跳过期或状态非在线 |
| `409` | `该设备已绑定到其他固定目录` | 同键不同目录 |

### `POST /api/projects/:project_id/shape`

请求体：

```json
{ "shape": "center", "pushed_commit": "abc123" }
```

只接受 `isolated -> center` 这一条迁移路径。门槛是**显式记录已推送 commit**：`pushed_commit` 必须是非空字符串，页面需提示“需先自行推送代码”，服务端不接受只改 `shape` 的隐式迁移。迁移成功后 `project.shape` 变为 `center`，并返回逐字段投影：

```json
{
  "project_id": "project-...",
  "name": "Atlas",
  "shape": "center",
  "status": "active",
  "created_at": 1700000000000,
  "archived_at": null,
  "pushed_commit": "abc123"
}
```

失败码：非 `center` 目标 `400 SHAPE_INVALID`；缺 `pushed_commit` 或空白 `400 迁移到中心式必须记录已推送 commit`；当前形态不是 `isolated` `409 只有隔离式项目可以迁移到中心式`；项目不可写沿用项目级错误。

## 审计事件

迁移会先写一条 `project_shape_migrated` 事件，再更新 `project.shape`：

- `session_id` = `project_id`
- `node_id` = `hub`
- `kind` = `project_shape_migrated`
- `payload_json` = `{project_id, from:"isolated", to:"center", pushed_commit}`
- `fd_started_at` / `fd_finished_at` = 迁移时刻

顺序很重要：事件先落盘，所以不存在“字段已改但没有 pushed_commit 记录”的中间态。若 `UPDATE` 失败，最多留下一条审计事件，项目形态保持不变。

## 边界

本层只负责绑定记录、目录冲突与形态门槛。任务调度、执行状态机、node 侧 worktree 创建与页面交互由后续层实现；它们必须复用这里的项目可见性口径和 `(project_id, node_id, cwd)` 三元组，不得在请求里另造一个根目录。
