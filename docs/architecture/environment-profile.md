# 环境档：资源库、项目级 profile 与会话物化

> 状态：本文按 v0.10.0 子任务 5/6 的已拍板设计更新。资源库与环境档的数据表见 [stage1-data.md](stage1-data.md)；本文描述的 CRUD API、物化器、三态判定与启动前动作**按 v0.10.0 设计，待实现确认**，不表示已经落地。
> 相关：[stage1-execution.md](stage1-execution.md)、[stage1-api.md](stage1-api.md)、[DESIGN-v0.11.md](../DESIGN-v0.11.md)

## 1. 边界与命名

按 v0.10.0 设计，待实现确认：

- 这是一套「资源库 → 项目级环境档 → 会话工作目录」的单向物化机制，不做「同步」：没有「另一台设备上的目录」概念，也没有设备到 Hub 的回流。
- 资源库是全局可复用资源；环境档挂在具体项目下；会话创建时可以选择一个环境档，node 在本次会话的隔离目录里物化。
- 物化范围只在会话 worktree：`<root_path>/.worktrees/fd-<session_id>/`。项目根 `<root_path>/.foundry/` 不是物化目标，也不应因物化而出现。
- 不改 agent 实现、不写 `if agent == "claude"` 这类分支；目录、文件与指路方式由 agent 支持清单里的 `workspace_config` 声明。支持清单编译进二进制，不联网更新。

## 2. 资源库四类资源

按 v0.10.0 设计，待实现确认：接口统一为 `GET/POST/DELETE /api/resources/{kind}`，`kind ∈ {provider, mcp, skill, config}`。`config` 对应可复用的 agent 配置片段（数据模型中的 `resource_config`）。

### 2.1 provider

| 字段 | 说明 |
|---|---|
| `provider_id` | 主键 |
| `name` | 展示名 |
| `kind` | `openai` / `anthropic` / `openai_compatible` |
| `base_url` | 上游地址 |
| `credential_id` | 指向凭证，**不存明文** |
| `default_model` | 可选默认模型 |

### 2.2 mcp

| 字段 | 说明 |
|---|---|
| `mcp_id` | 主键 |
| `name` | 展示名 |
| `transport` | `stdio` / `http` |
| `command` / `args_json` | `stdio` 时必填 |
| `url` | `http` 时必填 |
| `credential_id` | 可选凭证引用 |
| `env_json` | 可选；值里不许出现 secret 明文，只许引用 |

### 2.3 skill

| 字段 | 说明 |
|---|---|
| `skill_id` | 主键 |
| `name` | 展示名 |
| `description` | 说明 |
| `files_json` | 相对路径 + sha256 清单；内容来自内容区或内置模板 |
| `builtin` | 内置模板标记 |

### 2.4 config

| 字段 | 说明 |
|---|---|
| `config_id` | 主键 |
| `agent_kind` | 适用 agent 类型，`*` 表示通用 |
| `format` | `json` / `toml` / `text` |
| `body` | 配置片段内容 |

## 3. 凭证：只存指纹与 0600 文件

按 v0.10.0 设计，待实现确认：

- 创建资源时如果带 secret，写入 `<data_dir>/secrets/<credential_id>`；文件权限 `0600`，目录权限 `0700`。
- `credential` 表只保存 `secret_ref`（文件名）与 `fingerprint`，指纹格式为 `sha256[:12]`。明文 secret 不进数据库。
- API 响应中的凭证信息**只有 `fingerprint`**；日志、审计事件、轨迹与物化产物里也只有指纹，不出现 secret 明文。
- 创建带凭证的资源时写审计事件；删除资源时若仍被环境档引用，返回 `409` 并给出可读原因，不做静默解绑。
- 明文只允许存在于 `0600` secret 文件与运行时内存 / agent 进程环境；不得写入 `.foundry/`、agent 配置目录、前端响应或持久化状态。

测试口径按 v0.10.0 设计，待实现确认：对响应体、日志、审计事件和物化产物做 secret 子串 `grep`，命中即失败。

## 4. 项目级环境档

按 v0.10.0 设计，待实现确认：

- 环境档挂在 `project_id` 下，不做全局默认；一个项目可有多个环境档。
- 环境档引用 provider、config、零或多个 mcp 与 skill。
- 端点：`GET/POST /api/projects/{id}/profiles`、`PUT/DELETE /api/projects/{id}/profiles/{pid}`；写操作走审计。
- 会话创建 body 增加可选 `profile_id?: string`。未选择 profile 时按当前设备原样运行，页面明确提示「本会话未声明环境，结果不可复现」。
- 所有端点要求登录 cookie；项目级端点另做项目归属检查，未知项目返回可读的 `404`，归档项目不可写。

## 5. 物化范围与流程

### 5.1 只有会话 worktree 内的位置有效

按 v0.10.0 设计，待实现确认：node 启动 agent 时的 `cwd` 是 `<root_path>/.worktrees/fd-<session_id>/`，agent 读不到 `cwd` 之外的东西。

| 位置 | agent 能读到 | 是否物化目标 |
|---|---|---|
| `<root_path>/.foundry/` | 不能 | 否 |
| `<root_path>/.worktrees/fd-<sid>/.foundry/` | 能 | 是 |
| `<root_path>/.worktrees/fd-<sid>/<agent 配置目录>` | 能 | 是，按 `workspace_config` 放置 |

物化只在 `.worktrees/fd-<sid>/` 内发生；会话结束时随 worktree 一起清除。项目根不产生 `.foundry/`，其他会话的 worktree 不受影响。

### 5.2 物化步骤

按 v0.10.0 设计，待实现确认，物化器在 node 侧执行：

1. 解析所选环境档及其引用的资源。
2. 在 `<worktree>/.foundry/profile.json` 写入本次会话归属（骨架由执行链路先写，见 [stage1-execution.md](stage1-execution.md)），并填入所选 `profile_id`；不写任何 secret。
3. 生成 `<worktree>/.foundry/skills/...` 技能文件副本。
4. 按 `workspace_config.dirs` / `workspace_config.files` 放置目录与文件。
5. 按 `workspace_config.entry` 指路：
   - `auto`：到此为止，agent 自己会读；
   - `prompt`：首条提示追加「配置与技能在工作目录，请先读」；
   - `arg`：启动参数追加 `--config <worktree>/.foundry`。
6. `workspace_config.env` 声明需要环境变量指路的项目；值只引用凭证或运行时注入，不落明文。
7. 将物化结果三态写入执行记录（见第 6 节）。

物化是单向覆盖：重新物化以资源库内容覆盖工作目录副本，设备侧改动不回流。物化产物里 grep 不到 secret。

## 6. `workspace_config` 三态

按 v0.10.0 设计，待实现确认：支持清单中的 agent 声明形如：

```toml
[[agent]]
id   = "claude-agent-acp"
kind = "acp"

[agent.workspace_config]
dirs  = [".claude"]                # 工作目录内要放的目录
files = ["CLAUDE.md", "AGENTS.md"] # 要写的文件
entry = "auto"                     # auto | prompt | arg
env   = []                         # 需要环境变量指路的写这里
```

三态写执行记录，页面用三色标签：

| 状态 | 含义 | 标签 | 行为 |
|---|---|---|---|
| `已生效` | 物化后确认 agent 读取了配置（回读断言 / 日志验证） | 绿 | 允许声称配置生效 |
| `已放置` | 已写入声明位置，但无法验证 agent 读取 | 黄 | 附「未验证」 |
| `不支持` | 该 agent 声明里没有 `workspace_config` | 灰 | **不物化** |

`不支持` 必须附固定文案：**「该 agent 未声明配置约定，未物化」**。不得把「文件放进去了」直接说成「agent 已用上」；缺少声明时也不得猜测一个目录去写。

## 7. 启动前动作白名单

按 v0.10.0 设计，待实现确认：

- 启动前动作由 **node 在启动 ACP 之前执行**，退出码与耗时进执行轨迹；**不得交给 agent 自己跑**，否则等于给 agent terminal host capability，违反阶段 0 已拍板第 8 条。
- 只允许白名单命令，例如：
  ```text
  npm ci
  pnpm install --frozen-lockfile
  pip install -r <file>
  cargo fetch --locked
  ```
- 必须存在对应 lockfile，否则拒绝并给可读原因；白名单外命令一律拒绝，不提供「自定义命令」入口。
- 动作失败按执行失败处理；不伪造进度，不把安装动作写成 agent 的自主行为。

## 8. 端点汇总（最小集）

按 v0.10.0 设计，待实现确认：

```text
GET    /api/resources/{kind}                 # kind = provider | mcp | skill | config
POST   /api/resources/{kind}
DELETE /api/resources/{kind}/{resource_id}
GET    /api/projects/{id}/profiles
POST   /api/projects/{id}/profiles
PUT    /api/projects/{id}/profiles/{pid}
DELETE /api/projects/{id}/profiles/{pid}
```

会话创建沿用 `POST /api/sessions`，body 可带 `profile_id?: string`。全部端点要求登录 cookie；写操作进审计；凭证响应只有 `fingerprint`。

## 9. 测试面

按 v0.10.0 设计，待实现确认，实现完成后应能验证：

1. **物化位置**：产物只写在 `.worktrees/fd-<sid>/` 内，`<root_path>/.foundry/` 不存在。
2. **三态**：`workspace_config` 缺失时判 `不支持`、不物化，并出现固定文案「该 agent 未声明配置约定，未物化」。
3. **凭证泄漏**：物化产物全目录 `grep` secret 子串命中即失败；日志与审计事件同样断言。
4. **单向覆盖**：改设备上的物化文件后重新物化，产物被资源库内容覆盖。
5. **白名单**：白名单外命令被拒且理由可读；白名单命令缺 lockfile 被拒；动作由 node 执行、退出码与耗时进轨迹。
6. **清理**：会话结束后 worktree 与物化产物都不存在。
7. **引用保护**：被环境档引用的资源删除返回 `409` 且原因可读。
8. 100% 行覆盖。
