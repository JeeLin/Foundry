# 阶段 1：设备绑定与项目代码开关

本文补足 [stage1-api.md](stage1-api.md) 中没有覆盖的项目级设备绑定规则。项目是否启用代码区由 `project.has_code` 布尔值表示；一次性升级先按旧库 `project.shape` 映射（`center → has_code = 1`、`mirror`/`isolated → has_code = 0`、未知值回滚），再删除旧 `shape` 列，运行期没有 shape 字段。所有端点仍遵循统一前提：登录 cookie、未知项目返回 `404`、归档或非法状态项目返回 `409`、内部锁失败返回 `500 {"error":"state lock poisoned"}`。

## 绑定键与固定目录

绑定的唯一键是 `(project_id, node_id)`。每个项目与设备只允许一个固定根目录 `root_path`；调度器读取该目录作为任务 `cwd`，node 在其下按 `session_id`（即 `task_id`）建立隔离 worktree（完整路径 `<root_path>/.worktrees/fd-<session_id>`）。Hub 帧里的 `worktree_path` 不作为目录命名来源，重试产生新的 execution 但目录名跟随会话 id 而不是 execution id。同一执行不会覆盖根目录。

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

### `POST /api/projects` 中的 `has_code`

项目创建请求体只接受 `name` 与可选 `has_code` 布尔值；`GET /api/projects` 返回的每个 `ProjectPayload` 都带 `has_code`：

```json
{ "name": "Atlas", "has_code": true }
```

`ProjectPayload` 始终返回 `has_code`。HTTP 创建接口只接受布尔 `has_code`，没有 shape 字段、拒绝文案或迁移端点；旧库形态值仅在一次性迁移时参与映射（`center → 1`、`mirror`/`isolated → 0`、未知值回滚），运行期不读取、不投影、不拒绝。

## 边界

本层只负责绑定记录与目录冲突。任务调度、执行状态机、node 侧 worktree 创建与页面交互必须复用这里的项目可见性口径和 `(project_id, node_id, cwd)` 三元组，不得在请求里另造一个根目录。会话可通过 `POST /api/sessions` 可选携带 `project_id` 归入项目；promote 要求会话已有项目否则 `409`，demote 仅在 `pending`/`review` 时清除任务属性并把 `state` 置回 SQL `NULL`。
