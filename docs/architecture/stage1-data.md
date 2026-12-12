# Stage 1 数据模型（项目 / 会话 / 执行 / 资源库）

Foundry v0.10.0 子任务1 把对话与任务收敛进 `session`，项目以 `has_code` 取代三形态，并新增资源库与环境档的表。所有表无外键，归属由 storage 层显式业务校验；错误经 `StorageError` 向上传递，不吞错。

## 表结构

- `project(project_id, name, status, created_at, archived_at, has_code)`：`has_code` 取代旧三形态字段；归档只写 `status=archived` 与 `archived_at`。旧形态列已删除。
- `binding(binding_id, project_id, node_id, cwd, created_at)`：每个 `(project, node)` 一条固定目录绑定，`UNIQUE(project_id, node_id)`。
- `session(session_id, node_id, agent_id, origin, title, cwd, state, created_at, last_seq, project_id, prompt, done_when_criteria, done_when_description, needs_human_acceptance, failure_reason, allowed_node_ids_json, allowed_agent_ids_json, current_execution_id, updated_at)`：`state IS NULL` 表示对话；非空表示任务。`origin='task'` 的任务由旧 `task` 表迁入。任务失败必须带 `failure_reason`。
- `execution(execution_id, task_id, project_id, node_id, agent_id, state, reason, output_json, created_at, started_at, finished_at)`：`task_id` 语义已改为 `session_id`，一任务多执行，`failed` 必须带 `reason`。
- 资源库：`credential`、`resource_provider`、`resource_mcp`、`resource_skill`、`resource_config`；凭证表只存 `secret_ref` 与 `fingerprint`，明文 secret 永远不进数据库。
- 环境档：`env_profile`、`env_profile_mcp`、`env_profile_skill`；项目可建多个环境档，每个档引用 provider / config / MCP / skill。

## 迁移

`PRAGMA user_version` 按 0→2→3→4 单向递进（当前 `SCHEMA_VERSION = 4`，见 `crates/storage/src/lib.rs` 的 `SCHEMA_VERSION` 与 `Storage::migrate` 的迁移链），单事务执行，失败回滚并给出可读 `StorageError`：

1. 新库直接建全部表并写 `user_version=4`，不写迁移审计事件（避免占用全局事件序号）。
2. `user_version < 2` 时：老库若存在 `task` 表，把每行任务写入 `session`，生成不冲突的 `session_id`，`execution.task_id` 改为对应 `session_id`，旧 `task` 表随后删除；同一步把旧形态列映射为 `has_code`（`center→1`、`mirror|isolated→0`，空值或未知值报错停迁）并删除 `shape` 列。迁移审计事件仅在 `user_version == 0` 且存在旧 `task` 表时写入（`insert_migration_audit`，`session_id='hub-schema-migration'`、`node_id='hub'`），其余路径不写。
3. `user_version < 3` 时：`migrate_session_state_nullable` 把会话表旧运行时态 `Idle`（大小写不敏感）重写为 `NULL`——旧 `idle` 迁移为对话（`NULL`），不保留任务身份，属设计口径（对话即 `state IS NULL`）。`legacy_task_state` 对旧 `task.state` 同口径处理：`idle`/空值→`NULL`、`todo→pending`、其余合法六态原样搬入、未知值报错。

## 约束

- SQLite 沿用 `journal_mode=WAL` + `busy_timeout=5000`。
- 归档项目不可新建任务；归属不匹配返回可读 `StorageError`。
- 生产代码禁 `unwrap` / `expect` / `panic!` / 裸切片 / 吞错；行覆盖率 100%。
- 凭证永不物化、永不回显；只对外暴露 `fingerprint`。
