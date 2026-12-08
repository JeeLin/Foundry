# 环境档：资源库、环境声明与物化

> **状态：提案（草案）。** 本文是 `DESIGN-v0.11.md` §5 的下沉细节，尚未实施。
> 相关：`DESIGN-v0.11.md`、`capability-grant.md`、`stage3-git.md`、`stage3-asset.md`

## 1. 要解决的问题

一个任务能不能复现，取决于三件事：

```text
代码就位（代码区）   ← 已有设计
agent 能起（扫描 + 握手） ← 已有设计
agent 怎么配（模型 / MCP / 技能） ← 本文
```

第三件现在是「用户自己在每台机器上配好」，于是**同一个任务在不同设备上跑出的结果不同**，
而这台设备上「碰巧配对了」这件事没有任何记录。验收因此失去意义。

## 2. 命名边界：这不是「同步」

一旦叫「同步」，就会立刻滑向「设备间文件传输 / 通用同步引擎」，那是 `PRODUCT.md` 的
明确不做项。本文的机制是：

> **任务级的环境声明 → Hub 编译成物化动作 → node 在工作目录里物化。**

- 没有「另一台设备上的目录」这个概念，只有「Hub 上的资源库 + 项目里的引用」；
- 不搬依赖目录（沿用 `PRODUCT.md` 的不做项）；
- **物化是单向的**：Hub → 设备。设备上的改动不回流，要改就改资源库。

## 3. 资源库（设置里统一管理）

四类可复用资源，全局一份，项目引用。

### 3.1 provider（模型提供商）

| 字段 | 说明 |
|---|---|
| `provider_id` | 主键 |
| `name` | 展示名 |
| `kind` | `openai` / `anthropic` / `openai_compatible` |
| `base_url` | 上游地址 |
| `credential_id` | 指向 `credential`，**不存明文** |
| `default_model` | 可选 |

### 3.2 mcp_server

| 字段 | 说明 |
|---|---|
| `mcp_id` | 主键 |
| `name` | 展示名 |
| `transport` | `stdio` / `http` |
| `command` / `args_json` | `stdio` 时必填 |
| `url` | `http` 时必填 |
| `credential_id` | 可选 |
| `env_json` | 可选；**值里不许出现 secret 明文**，只许引用 |

### 3.3 skill

| 字段 | 说明 |
|---|---|
| `skill_id` | 主键 |
| `name` | 展示名 |
| `description` | 说明 |
| `files_json` | 文件清单（相对路径 + sha256）；内容存内容区（`asset`）或内置模板 |
| `builtin` | 内置模板标记 |

### 3.4 agent_config（配置片段）

| 字段 | 说明 |
|---|---|
| `config_id` | 主键 |
| `agent_kind` | 适用 agent 类型，`*` 表示通用 |
| `format` | `json` / `toml` / `text` |
| `body` | 片段内容 |

### 3.5 credential（四类共用）

```sql
CREATE TABLE credential (
  credential_id TEXT PRIMARY KEY,
  name          TEXT NOT NULL,
  kind          TEXT NOT NULL,          -- provider | mcp | remote | generic
  username      TEXT,
  secret_ref    TEXT NOT NULL,          -- 文件名，不存明文
  fingerprint   TEXT NOT NULL,          -- sha256[:12]，API 只回这个
  created_at    INTEGER NOT NULL
);
```

文件落在 `<data_dir>/secrets/<credential_id>`，文件 `0600`、目录 `0700`。
API 响应里**只有 `fingerprint`**；日志、轨迹、审计事件里**只有 `fingerprint`**。

## 4. 环境档（项目级引用）

```sql
CREATE TABLE env_profile (
  profile_id   TEXT PRIMARY KEY,
  project_id   TEXT NOT NULL,
  name         TEXT NOT NULL,
  agent_id     TEXT NOT NULL,           -- 指向支持清单里的 agent
  provider_id  TEXT,
  config_id    TEXT,
  pre_actions_json TEXT,                -- 白名单启动前动作，见 §6
  created_at   INTEGER NOT NULL,
  updated_at   INTEGER NOT NULL
);

CREATE TABLE env_profile_mcp (
  profile_id TEXT NOT NULL,
  mcp_id     TEXT NOT NULL,
  PRIMARY KEY (profile_id, mcp_id)
);

CREATE TABLE env_profile_skill (
  profile_id TEXT NOT NULL,
  skill_id   TEXT NOT NULL,
  PRIMARY KEY (profile_id, skill_id)
);
```

- **项目级，不做全局默认。** 全局默认会变成「悄悄改变了所有任务」的隐藏变量。
- 一个项目可有多个环境档；会话创建时选一个，**不选就是「用设备当前原样」**，
  此时页面上明确标「本会话未声明环境，结果不可复现」。

## 5. 物化：放在哪、agent 怎么读到

### 5.1 只有工作目录内的位置有效

node 启动 agent 时的 `cwd` 是 `<root_path>/.worktrees/<session_id>/`。
**agent 读不到 `cwd` 之外的任何东西**，所以：

| 位置 | agent 能读到 |
|---|---|
| `<root_path>/.foundry/`（项目根） | 不能，不在 `cwd` 内 |
| `<root_path>/.worktrees/<sid>/.foundry/` | 能 |

物化只在**会话工作目录内**发生，会话结束随 worktree 一起清掉，不留残留。

### 5.2 目录由 agent 决定

不同 agent 认不同的目录名与文件名（`.claude/`、`CLAUDE.md`、`AGENTS.md`、自己的配置目录……）。
**我们不自建适配器，也不在代码里写 `if agent == "claude"`。** 由支持清单声明：

```toml
[[agent]]
id   = "claude-agent-acp"
kind = "acp"

[agent.workspace_config]
dirs  = [".claude"]                # 沙箱内要放的目录名
files = ["CLAUDE.md", "AGENTS.md"] # 要写的文件名
entry = "auto"                     # auto | prompt | arg
env   = []                         # 需要环境变量指路的写这里
```

物化器（node 侧）：

```text
1. 生成 <worktree>/.foundry/profile.json   物化记录（审计用）
2. 生成 <worktree>/.foundry/skills/...     技能文件副本
3. 按 workspace_config.dirs / files 放置
4. 按 entry 决定是否额外指路：
   auto   → 到此为止，agent 自己会读
   prompt → 首条提示里追加「配置与技能在工作目录，请先读」
   arg    → 启动参数加 --config <worktree>/.foundry
5. 记录物化结果（见 §5.3）
```

### 5.3 三态判定：不假设「放进去就生效」

| 状态 | 含义 | 页面 |
|---|---|---|
| `已生效` | 物化后 agent 确实读取了（回读断言 / 日志验证） | 绿 |
| `已放置` | 已写入声明位置，但无法验证它读了 | 黄，附「未验证」 |
| `不支持` | 该 agent 声明里没有 `workspace_config` | 灰，**且不物化** |

**第三态必须存在。** 否则我们会宣称「配好了」而 agent 根本没看——比不配更糟，
因为用户会信任一个不成立的配置。

> 取舍：支持清单编译进二进制、不联网更新，所以新 agent 的 `workspace_config`
> 要靠一次版本发布来补。换来的是行为一致、可审计；代价是新 agent 支持慢一拍。

## 6. 启动前动作（白名单）

任务常常需要「依赖就位」。允许，但**只走白名单**：

```text
npm ci            （要求 lockfile 存在）
pnpm install --frozen-lockfile
pip install -r <file>
cargo fetch --locked
```

- 必须带 lockfile，否则拒绝并给可读原因；
- 记审计事件（命令、退出码、耗时）；
- **不在白名单里的一律拒绝**，不做「自定义命令」入口。

理由：不允许它跑，任务就只能指望「设备上碰巧装好了」——那比白名单更不可控。

## 7. 两条硬约束

1. **凭证永不物化。** provider key、MCP token 只存在于 node 内存与 agent 进程环境。
   物化产物（`.foundry/` 与 agent 目录）里**不许出现任何 secret**。
   必须有一条负样本用例钉住：物化后对产物做 `grep`，命中即失败。
2. **物化单向。** 设备上的 agent 目录不回流。要改配置就改资源库。

## 8. 端点（最小集）

```text
GET    /api/resources/providers           列表（只回 fingerprint）
POST   /api/resources/providers           新建
DELETE /api/resources/providers/{id}
GET    /api/resources/mcp
POST   /api/resources/mcp
GET    /api/resources/skills
POST   /api/resources/skills
GET    /api/resources/configs
POST   /api/resources/configs
GET    /api/projects/{id}/profiles
POST   /api/projects/{id}/profiles
PUT    /api/projects/{id}/profiles/{pid}
DELETE /api/projects/{id}/profiles/{pid}
```

全部走登录 cookie + 项目归属检查；写操作进审计事件。

## 9. 测试面

1. **物化位置**：断言只写在 `.worktrees/<sid>/` 内，`<root_path>/.foundry/` 不存在。
2. **三态**：`workspace_config` 缺失时判 `不支持` 且**不物化**（负样本）。
3. **凭证泄漏**：物化产物全目录 grep secret 子串，命中即红；日志与审计事件同样断言。
4. **单向**：改设备上的物化文件后重新物化，产物被覆盖（行为即证据）。
5. **白名单**：不在白名单的命令被拒且理由可读；白名单命令缺 lockfile 被拒。
6. **清理**：会话结束后 worktree 与物化产物都不存在。

## 10. 分期

本设计对应 `DESIGN-v0.11.md` 的 **D2.5**，必须早于代码区（D3）。

理由：没有它，任务在设备上跑出的结果不可复现，后面所有「验收」都不成立——
diff 对了也可能只是设备碰巧配对了。
