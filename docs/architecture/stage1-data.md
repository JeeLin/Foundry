# Stage 1 数据模型（项目 / 任务 / 执行）

Foundry v0.10.0 子任务1 定义项目、项目-设备绑定、任务、执行四张 SQLite 表。所有表无外键，归属由 storage 层显式业务校验；错误经 `StorageError` 向上传递，不吞错。

## 四张表

- `project(project_id, name, shape, status, created_at, archived_at)`：项目是产品主轴。`shape` 取协议常量 `center|mirror|isolated`，`status` 取 `active|archived`。归档只写 `status=archived` 与 `archived_at`，不删行，历史任务与执行仍可读。
- `binding(binding_id, project_id, node_id, cwd, created_at)`：每个 `(project, node)` 一条固定目录绑定，`UNIQUE(project_id, node_id)`。仅可物理删除绑定，不影响项目。
- `task(task_id, project_id, title, prompt, done_when_criteria, done_when_description, allowed_node_ids_json, allowed_agent_ids_json, needs_human_acceptance, state, failure_reason, created_at, updated_at)`：`state` 取 6 个任务状态常量之一；`failed` 必须带 `failure_reason`。归档项目不可新建任务。
- `execution(execution_id, task_id, project_id, node_id, agent_id, state, reason, output_json, created_at, started_at, finished_at)`：一任务多执行，`failed` 必须带 `reason`。

## 状态常量单一来源

`crates/protocol/src/stage1.rs` 导出 `TASK_STATE_*` 与 `EXECUTION_STATE_*` 等常量及 `TaskState` / `ProjectShape` 等枚举的 `as_str` / `from_wire` / `from_str`。storage 与 UI 共用这些常量；未知 wire 值返回 `None` / `Err`，不 panic。

## 约束

- SQLite 沿用 `journal_mode=WAL` + `busy_timeout=5000`。
- 归档项目不可新建任务；归属不匹配返回可读 `StorageError`。
- 生产代码禁 `unwrap` / `expect` / `panic!` / 裸切片 / 吞错；行覆盖率 100%。
