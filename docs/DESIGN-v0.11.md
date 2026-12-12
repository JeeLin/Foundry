# DESIGN v0.11 · 产品结构重设计（提案）

> **状态**：提案，待用户审核。审核通过前**不修改** `PRODUCT.md` / `ROADMAP.md` / `AGENTS.md`，也**不改代码**。
>
> 本文不回答「怎么做」，只回答三件事：**产品由什么组成**、**每个名词的准确定义**、**这次重设计让现有文档与代码的哪些地方失效**。
> 机制细节见 `docs/architecture/`，阶段排期见 `docs/ROADMAP.md`。

---

## 1. 一句话定义

> **项目是容器；容器里是会话；会话写上验收要求就是任务；任务每跑一次就是一次执行，而执行本身就是一次会话。**

```text
project
 ├─ 代码区（可选）
 └─ session
      ├─ 没有任务属性  →  普通对话
      └─ 有任务属性    →  任务
            └─ execution（1:N，每次执行 = 一次 ACP session）
```

这四层是**唯一**的结构。本文出现的所有其它名词（代码区、内容区、远端、凭据、产出、收件）都必须能挂到这四层上，否则不进产品。

---

## 2. 名词定义（避免歧义，本节是权威）

| 名词 | 定义 | 是不是独立实体 |
|---|---|---|
| **项目 project** | 长期存在的容器：一个代码区（可选）+ 一个内容区 + 若干会话。可归档，不可删除。 | 是（表） |
| **会话 session** | 一次 ACP 会话：一个 agent 进程、一个 cwd、一条消息流。**唯一真实存在的执行单位。** | 是（表） |
| **任务 task** | **不是实体**，是会话上的一组属性：`done_when_criteria` / `done_when_description` / `needs_human_acceptance` / `state`。有这组属性 = 任务；没有 = 普通对话。 | **否**（是 session 的字段） |
| **执行 execution** | 一次执行记录：这次交给了哪台设备的哪个 agent、起止时间、失败原因、产出引用。底层就是一次 session。 | 是（表） |
| **代码区** | 项目上的一个可选能力：一个 Hub 管理的 Git 裸仓库 + 0..N 个远端。 | 是（表） |
| **内容区** | 项目上的一个常驻区域：`asset` 列表，主要来源是任务产出。 | 是（表） |
| **产出物 asset** | 一个文件 + 它的 sha256 + 来源会话/执行。 | 是（表） |
| **远端 remote** | 代码区的一个远端仓库配置：url + 凭证 + 策略（`pull` / `push` / `push_pull`）。 | 是（表） |
| **凭证 credential** | 访问远端的凭据。独立存储，可被多个远端复用。 | 是（表） |

**两条必须记住的判定**：

1. `session.state IS NULL` → 对话；`session.state IS NOT NULL` → 任务。**转换对称**：删掉验收要求，任务退回对话。
2. 任务与对话**不拆表**。一个会话在生命周期里可以来回切换身份。

---

## 3. 会话：对话与任务是同一个东西的两面

### 3.1 状态机

```text
         写上验收要求               派发                  跑完
对话 ─────────────────→ 待办 ──────────→ 在跑 ──────────→ 待验收 ─┬─→ 已完成
（state NULL）        pending    queued  running  review           └─→ 失败 failed
   ↑                                                                    │
   └──────────── 删掉验收要求（仅 pending / review 可回退）←────────────┘
```

- **对话 → 任务**的唯一入口：给这个会话写了 `done_when`。
- **任务 → 对话**的唯一出口：删掉 `done_when`，且当前状态是 `pending` 或 `review`（在跑与失败不允许“假装无事发生”）。
- 六态沿用现有常量 `pending` / `queued` / `running` / `review` / `done` / `failed`，不新增状态。

### 3.2 谁可以写 `state`

| 主体 | 权限 |
|---|---|
| 用户 | 全权 |
| agent | **只能提草案**：调 `hub.task.draft_done_when` 写入 `task_draft`，**不能直接改 `state`** |
| 调度器 | 只能推进 `pending → queued → running` |
| node | 只能上报 `running → review / failed` |

草案在**该会话的消息流里**以卡片形式出现（「agent 建议验收标准：[采纳] [修改] [忽略]」），不设独立收件箱页面。

### 3.3 执行与重试

```text
任务（同一组 done_when 属性）
 ├─ execution #1 → session A → 失败（设备 1）
 └─ execution #2 → session B → 成功（设备 2）   ← 换设备才允许重试
```

- `session` 记**过程**（消息、事件、轨迹）；`execution` 记**结果**（状态、原因、产出）。
- 任务重试 = **新开一个 session**，旧 session 保留可查。
- `session.execution_id` 指回执行记录；`execution.session_id` 是同一个事实的另一侧，二者只在一个地方写。

---

## 4. 项目

### 4.1 结构

```text
project
 ├─ 内容区（永远存在，可以为空）
 ├─ 代码区（可选；has_code 开关）
 └─ session（0..N）
```

**形态取消。** 原来的 `center / mirror / isolated` 三形态作废，改为一个布尔能力：**代码区开 / 关**。

### 4.2 代码区

```text
代码区
 ├─ Hub 裸仓库（必有，Hub 是唯一真相源）
 │    <data_dir>/repos/<repo_id>.git
 └─ 远端 0..N（各自独立配置）
      ├─ url
      ├─ 凭证（可空 = 匿名只读）
      └─ 策略：pull | push | push_pull
```

- **对接 Git 平台 = 配一个远端 + 一个凭证。** 平台 API（issue / PR / checks）复用同一份远端与凭证配置，**不另开一套「平台配置」**。
- 推送顺序固定：**先推 Hub 裸仓库，再同步远端**。任何时刻 Hub 都是真相源。
- 没有远端是**正常状态**：仓库照常工作，任务分支推本地，页面出 diff，验收只看人工判断。

详见 `docs/architecture/stage3-git.md`（本次一并产出）。

### 4.3 内容区

- 内容区的主要来源是**任务产出**，不是人手动上传。
- 存储上是 `asset` 表，`source_session_id` / `source_execution_id` 可空；空值 = 人手动上传。
- **不做文件管理器**：不建文件夹、不做批量操作、不做跨版本对比 UI。需要对比就点进对应会话看。
- 大小上限可配，默认 25 MB；只接受单文件上传，**没有「上传目录」这个概念**。

详见 `docs/architecture/stage3-asset.md`（本次一并产出）。

---

## 5. 首页与导航

```text
┌──────────────────────────────────────────┐
│ 输入框：[说话…]       项目：[未选择 ▾]     │  不选项目 = 无项目对话
├──────────────────────────────────────────┤
│ 待办 (n)  │  在跑 (n)  │  待验收 (n)      │  只显示 state 非空的会话
├──────────────────────────────────────────┤
│ ▸ 最近对话（折叠）                        │  所有会话，无项目置顶
└──────────────────────────────────────────┘
```

四条规则：

1. **首页不是项目列表。** 项目从侧栏/导航进入；首页只回答「今天要做什么」。
2. **三栏只装任务**（`state IS NOT NULL`），对话不进三栏，但必须有入口 → 折叠区。
3. **不选项目 = 无项目对话**（`project_id IS NULL`），这是合法长期状态，**不是脏数据**。不设「收件箱项目」这类内置实体。
4. **无项目会话不能派任务**。要派 → 先归项目（会话上提供「移到项目」动作，历史不动）。

### 5.1 设置

设备 / agent / 凭证全部进设置。首页最多显示一行摘要（几台在线、有无异常）。

### 5.2 资源库与环境档

设置里统一管理四类可复用资源：**provider（提供商）/ mcp_server / skill / agent_config**，
项目里通过**环境档**引用它们。会话创建时物化到工作目录，agent 才能用上。

**为什么这不是「同步」**：一旦叫同步就会滑向「设备间文件传输」，那是明确不做项。
这里的机制是「任务级的环境声明 → Hub 编译成物化动作 → node 在工作目录里物化」，
**单向、不搬依赖目录、不回流**。

**物化只发生在会话工作目录内**（`<root_path>/.worktrees/<session_id>/`），
因为 node 启动 agent 时 `cwd` 就是这里，`cwd` 之外 agent 读不到。
放哪个目录名**由 agent 的支持清单声明**（`workspace_config.dirs / files / entry`），
我们不自写适配器、不在代码里按 agent 名特判。

三态判定：`已生效` / `已放置（未验证）` / `不支持`。
**第三态必须存在**——宣称「配好了」而 agent 根本没读，比不配更糟。

细节见 `docs/architecture/environment-profile.md`。

### 5.3 不做插件体系

**结论：不做。直接写代码。**

判据是「**第二个实现者出现之前，不做抽象**」：

| 原本想用插件解决 | 现在的答案 |
|---|---|
| 增加新的 provider / MCP 类型 | 它们是**数据**，配置里加一行 |
| 增加新的 git 平台 / 资源类型 | 是**代码**；等第三个实现者出现且共享 80% 逻辑时再抽 trait |

`PRODUCT.md` 原有的「前端注册点 + Hub 编译期 trait」口径**保留**，
但第一版不为它做任何抽象层。

### 5.4 接入引导（形态 B）

设备接入页除了给出可复制的**一键命令**（用户在自己终端执行，token 不进模型上下文），
再给一段**不含任何凭证**的 agent 交接提示词：

> 「我要在这台机器上接入 Foundry。请先运行 `uname -sm` 告诉我系统架构，
> 然后我把网页上生成的安装命令贴给你确认，我自己执行完把结果告诉你。」

**明确不做** agent 全自动接入（提示词里带 token、agent 自己下载安装）。理由：
join token 会进模型上下文与第三方日志；agent 装的二进制无法校验来源；
失败现场在 agent 会话里，排障成本远高于用户自己敲一行命令。

---

## 6. 验收基于产出，不是基于状态

> **任务完成 = 产出一份「东西」+ 一份「这是对的东西」的证据。**

| 项目类型 | 产出 | 证据 |
|---|---|---|
| 有代码区 | 分支 + diff | 测试结果 / CI |
| 无代码区、有内容 | 新版本文件 | 变更对比 |
| 纯对话 | 结论文本（agent 自写总结） | 人工阅读 |

- 验收面统一叫**产出物面板**，验收就是看这个面板点通过 / 驳回。
- **总结由执行者自己写**（作为产出物），不额外起「管家」角色、不额外调模型。

---

## 7. 能力授予：Hub 不向 agent 暴露 API

### 7.1 原则

> **Hub 不向 agent 暴露 API，只暴露「被授予的能力」。**
> 能力默认关闭，由用户在会话中显式授予，随会话生命周期失效，每次调用进审计。

这条同时是阶段 4（REX）的基础——**REX 不是独立机制，它是这套能力框架的第一个使用者。**

### 7.2 授予表

| 能力 | 作用 |
|---|---|
| `hub.task.draft_done_when` | 提任务验收标准草案 |
| `hub.task.read_own` | 读自己这个会话/任务的数据 |
| `hub.project.read` | 读当前项目摘要 |
| `hub.asset.write` | 把产出写进内容区 |
| `res.*` | 阶段 4：资源访问（DB / SSH / S3 …） |

### 7.3 四条硬规则

1. **默认全关**。没授予就是没有——agent 的工具列表里看不到该项，不是灰按钮。
2. **令牌绑定会话**：`session_id + 授予的能力集 + 过期时间`，会话结束即失效，不能跨会话复用。
3. **每个调用写审计**：谁授予、谁调用、参数摘要、结果状态。参数里不许带凭据。
4. **Hub 侧做最终校验**：令牌说「可以起草」，Hub 仍只允许在**该会话所属项目**内起草。

### 7.4 传输方式

走 **ACP 工具调用**：能力以 ACP tool 的形式暴露，agent 调 tool → node 转发 → Hub 校验。**agent 手里没有任何凭据**，凭据在 node 侧。

---

## 8. 取消管家

「管家」作为实体删除。它原本的四件事各有新主人：

| 管家职责 | 取消后 |
|---|---|
| 接意图 | 首页输入框 |
| 建派任务 | 现有「建任务 + 派发」不变 |
| 督进度 | 首页三栏 + 项目摘要 |
| 写总结 | 执行者自己写，作为任务产出物 |

**结论**：Hub 不再主动发起任何模型调用。用户想「让 agent 帮我拆任务」，就在一个会话里说出来，agent 输出草案，用户点确认。

---

## 9. 数据模型（提案，未实施）

```sql
project
  project_id, name, status, created_at, archived_at,
  has_code INTEGER NOT NULL DEFAULT 0        -- 取代 shape

session                                    -- 由原 task 表演化
  session_id PK, project_id NULL, node_id, agent_id, cwd,
  title, prompt,
  done_when_criteria NULL, done_when_description NULL,
  needs_human_acceptance INTEGER NOT NULL DEFAULT 0,
  state NULL,                                -- 空 = 对话
  failure_reason NULL,
  current_execution_id NULL,
  created_at, updated_at

execution                                  -- 字段基本不变
  execution_id, session_id, project_id, node_id, agent_id,
  state, reason, output_json, created_at, started_at, finished_at

task_draft                                 -- agent 提的 done_when 草案
  draft_id, session_id, criteria, description, created_at, resolved

project_repo                               -- 代码区（has_code=1 时必有）
  repo_id, project_id, storage_path, default_branch, created_at

repo_remote                                -- 0..N
  remote_id, repo_id, name, url, policy(pull|push|push_pull),
  is_push_default, is_pull_default, created_at, updated_at

repo_credential                            -- 凭据池
  credential_id, repo_id, kind, username NULL, secret_ref, fingerprint

remote_credential                          -- 多对多
  remote_id, credential_id

asset                                      -- 内容区
  asset_id, project_id, source_session_id NULL, source_execution_id NULL,
  filename, mime, size, sha256, storage_path, created_at

capability_grant                           -- 能力授予
  grant_id, session_id, capability, granted_by, granted_at, revoked_at NULL

git_outbox                                 -- 唯一的对外写出口
  outbox_id, kind, project_id, session_id NULL, execution_id NULL,
  payload_json, idempotency_key UNIQUE, state, attempts,
  last_error, next_attempt_at
```

**沿用的既有裁定**：不加外键，归属由业务层显式校验并给可读错误；SQLite `journal_mode=WAL` + `busy_timeout`；生产代码禁 `unwrap` / `expect` / `panic!` / 裸切片 / 吞错。

### 9.1 迁移

| 旧 | 新 |
|---|---|
| `shape = 'center'` | `has_code = 1` |
| `shape = 'mirror'` | `has_code = 0` |
| `shape = 'isolated'` | `has_code = 0` |
| `task` 表 | `session` 表（任务属性原样搬入） |
| `task.state` 为六态之一 | `session.state` 同值（旧 `idle`/空值→对话 `NULL`、`todo→pending`，见 stage1-data 迁移段） |

**旧 `shape` 端点已删（请求返回 `404`）、建项目请求体的 `shape` 字段不被消费**（`ProjectRequest` 只读 `name` 与 `has_code`，未知字段被反序列化忽略）；历史库里旧 `shape` 列的值由一次性迁移映射（见上表），未知或空值报错停迁并给可读原因，不静默猜测。

---

## 10. 与「明确不做」的关系

`PRODUCT.md` 现有的「不做清单」**基本全部保留**，只改一条的措辞：

| 原措辞 | 问题 | 建议新措辞 |
|---|---|---|
| 「通用文件同步引擎」 | 会连「内容区」一起否掉 | 「**把代码区做成目录同步 / 设备间 P2P 文件传输**」 |

其余不变：多用户 / RBAC、DAG 调度器、issue 双向同步、分布式推理、多态 Resource 抽象、设备级多资源管理台、看板过滤搜索批量、主题色、金额折算、跨执行对比、全局任务流、磁盘清理预演、执行间接力、定时任务、代装 agent、自写 ACP 适配器、读 agent 私有库、回放历史消息。

**新增一条不做**：

> **不做管家 / 任何 Hub 主动发起的模型调用。** 需要模型能力时，用户在会话里让 agent 做。

---

## 11. 影响面（逐条，供审核用）

### 11.1 文档

| 文件 | 动作 | 关键改动 |
|---|---|---|
| `docs/PRODUCT.md` | **重写** | 顶层换成本文 §1 的定义；功能清单按「项目 / 会话 / 代码区 / 内容区 / 能力」重组；「不做清单」按 §10 改一条、加一条 |
| `docs/ROADMAP.md` | **重写阶段 1 与阶段 3** | 阶段 1 讲「会话单表 + 项目容器」；阶段 3 讲「代码区深化 + 平台融合 + 收件」；删除「镜像式接上游」与「管家」两项 |
| `docs/architecture/stage1-binding.md` | **改** | 删除 `POST /api/projects/{id}/shape` 整节与 `project_shape_migrated` 事件；改讲 `has_code` 开关 |
| `docs/architecture/stage1-data.md` | **改** | 四表 → 新表结构（§9） |
| `docs/architecture/stage3-git.md` | **新增** | 代码区、远端、凭证、推拉、平台 API |
| `docs/architecture/stage3-asset.md` | **新增** | 内容区 |
| `AGENTS.md` | **改表述，不动编号** | 约束 2 / 3 / 10 / 18-A 中涉及三形态、connector、资源授予的表述对齐本文；编号是稳定契约，**一律不改号** |

### 11.2 代码（当前实装指向）

| 位置 | 现状 | 影响 |
|---|---|---|
| `crates/protocol/src/vocabulary.rs`（符号：`TaskState` 词表） | 当前已无 `ProjectShape`、`LEGACY_PROJECT_SHAPES`、`reject_legacy_project_shape`、`reject_project_shape_field`、`has_code_wire_value` 等旧值识别/拒绝逻辑 | `ProjectShape` 已删除，运行期不再识别或拒绝旧 `shape` 值；历史数据的 `shape` 仅由一次性 DB 迁移映射为 `has_code`。 |
| `crates/storage/src/lib.rs`（`migrate_project_shapes`，`Storage::migrate` 迁移链） | 旧 `project.shape` 列 | 映射为 `has_code`（`center→1`、`mirror|isolated→0`、空/未知报错）后删除 `shape` 列；`SCHEMA_VERSION = 4` |
| `crates/storage/src/lib.rs`（`migrate_task_rows` / `legacy_task_state`） | 旧 `task` 表 | 任务行搬入 `session` 表（任务属性可空；旧 `idle`/空值→对话 `NULL`、`todo→pending`） |
| `crates/storage/src/lib.rs`（`execution` 表与 `insert_execution`） | `execution(task_id, ...)` | `task_id` 改存 `session_id` |
| `crates/hub/src/http.rs`（路由表） | `POST /api/projects/{id}/shape` 等旧 shape 端点 | 已删除，请求返回 `404` |
| `crates/hub/src/http.rs`（`create_task` / `promote_session`） | `POST /api/projects/{id}/tasks` | 建任务 = 带 `done_when` 建会话；对话经 `promote` 进 `pending` |
| `crates/hub/src/http.rs`（`ProjectRequest`） | `POST /api/projects` | 请求体只读 `name` + `has_code`；旧 `shape` 字段不被消费 |
| `packages/web/src/App.vue`（`HomePage` 渲染分支，`activePage === 'home'`） | 项目 → 看板入口 | 首页 = `HomePage.vue`「composer 输入框 + pending/running/review 三栏 + 最近对话」（`GET /api/home`） |
| `crates/hub/src/scheduling.rs`（`filter_candidates`） | 任务调度 | 按 `session.state IS NOT NULL` 取候选；过滤不读 `has_code` |
| `crates/node/src/task.rs`（`TaskRunner` / `profile_skeleton`） | 任务执行 | 会话执行，逻辑不变；骨架三键不带 `fd_`，物化终态键带 `fd_` |

本表按当前实装回填，一律用符号定位、不写行号（行号随无关编辑漂移）。

### 11.3 已完成的 v0.10.0 工作怎么算

- v0.10.0 已实现的「项目 / 任务 / 执行」四表与看板，**结构被本提案部分取代**；
- 但其中的调度、绑定、worktree、失败原因、验收门槛**全部保留**，只是换了承载表名；
- 建议：**先按本提案改文档，v0.10.0 作为「已交付但被取代」记录在案**，不删历史。

---

## 12. 分期（建议）

| 期 | 内容 | 验收 |
|---|---|---|
| **D1** | 会话单表 + 项目 `has_code` + 迁移 | 老库能升级（`user_version 0→2→3→4`，旧 `shape` 值映射 `center→1`、`mirror|isolated→0`，空/未知值报错）；旧 shape 端点 `404`，建项目请求体 `shape` 字段不被消费 |
| **D2** | 首页（输入框 + 三栏 + 最近对话）+ 无项目会话 | 不建项目也能对话；写 `done_when` 即进待办 |
| **D2.5** | 资源库 + 环境档 + 物化（含 `workspace_config` 三态） | 会话能声明环境；物化产物里 grep 不到 secret |
| **D3** | 代码区：建仓 / 绑远端 / push / pull | 任务分支推到 Hub 仓库，页面出 diff |
| **D4** | 内容区：任务产出入库 + 手动上传 | 任务详情能看到产出物面板并验收 |
| **D5** | 能力授予框架（含 `draft_done_when`） | agent 指导草案，用户确认后任务成立 |
| **D5.5** | 子任务依赖：`task_depends_on` + 前置完成触发后置 | 前置全 `done` 后后置自动可派发；成环被拒 |
| **D6** | 平台融合：PR / checks / issue 导入 | issue 进、PR 出、CI 当判据 |
| **D7** | REX：资源访问 | 任务声明才能访问资源，凭据不进上下文 |
| **D8** | AI Gateway：凭据中介 + 额度 + 撤销 | 单次任务超限被拦；撤销后令牌立即失效 |

D1–D2 是这次重设计的**最小可验证单位**：能证明「概念收敛后产品真的更简单」。

**D2.5 必须早于 D3。** 没有环境声明，任务在设备上跑出的结果不可复现，
「分支 + diff + 验收」这套的前提（结果可归因于本次改动）就不成立。

**D8 放最后**（用户裁定）。要点已记录在 `docs/architecture/ai-gateway.md`，
不在此阶段之前实施。

---

## 12.1 落地顺序里已拍板的约束

| 约束 | 裁定 |
|---|---|
| 代码区形态 | Hub 是 Git 仓库管理者；需要同步上游时**配置地址 + 凭证**，支持推拉 |
| 上游数量 | 支持多个远端；每个远端独立 `policy`（pull / push / push_pull） |
| 推拉顺序 | `push_pull` 一律**先推 Hub 仓库、再同步上游**；Hub 是唯一真相源 |
| 无上游 | 是正常创建路径，不是残缺状态；推送止于 Hub 仓库，验收走人工 |
| PR 回填 | 接受任意 `http(s)` URL，无域名白名单；服务器不主动抓取；`verified_by=manual` 不参与自动判定 |
| 轮询 | 仅在该远端已登记凭证时轮询；否则永久显示「未验证 / Hub 未读取该 PR 状态」 |
| 冲突处理 | 默认只报错不自动合并；可派 `sync_conflict` 会话给 agent，但 agent **不能 push**，且必带人工验收 |
| 子任务 | **只做依赖，不做父子树**；`task_depends_on` 任意 DAG；前置全 `done` 才可派发 |
| 依赖触发 | **事件驱动**：前置进 `done` 时通知后置，不轮询 |
| 前置失败 | **不传播**；后置停在 `pending`，页面提示「有前置失败，可能无法继续」 |
| 进度展示 | **禁止**汇总进度（「2/5 完成」）；只许客观事实（「还有 2 项前置未完成」） |

---

## 13. 待用户拍板的开放项

1. **迁移策略**：已按一次性 DB 映射落地（`center→has_code=1`、`mirror|isolated→0`，空/未知值报错停迁，旧 shape 端点 `404`）；是否另需面向旧库的独立修复工具，待拍板。
2. **v0.10.0 的处置**：作为「已被取代」保留历史（本文建议），还是要回滚重做？
3. **D5 是否提前**：`draft_done_when` 是「agent 主导」的核心体验，是否提到 D3 之前？
4. **能力授予的凭证形态**：会话级短期令牌（本文建议）是否足够，还是希望在设置里看到「已授予能力」的全局视图？
5. **资源库作用域**：全局一份（本文建议）还是每项目各一份？
6. **物化目录是否允许手改**：第一版单向覆盖（本文建议），还是保留用户手改？
7. **D8 的额度语义**：超限硬中断还是只告警？

---

## 14. 本文与其他文档的关系

- 本文通过审核后，**§1 的定义升格为 `PRODUCT.md` 的开头**；
- §2 的名词表升格为 `PRODUCT.md` 的名词规范，其它文档一律引用，不得自行改称；
- §3–§8 的机制细节下沉到 `docs/architecture/`；
- §9 的数据模型在实施前还要走一次 schema 评审（因为涉及迁移）。

### 14.1 已产出的下沉文档

| 文档 | 覆盖 | 对应期 |
|---|---|---|
| `docs/architecture/stage3-git.md` | 代码区：Hub 仓库、多远端、凭证、推拉、平台融合 | D3 / D6 |
| `docs/architecture/stage3-asset.md` | 内容区：任务产出、存储、无文件管理器 | D4 |
| `docs/architecture/capability-grant.md` | 能力授予：默认全关、会话级令牌、REX 作首个消费者 | D5 / D7 |
| `docs/architecture/environment-profile.md` | 资源库 + 环境档 + 物化 + `workspace_config` 三态 | D2.5 |
| `docs/architecture/subtask-dependency.md` | 子任务依赖：拆分来源、前置触发、成环拒绝 | D5.5 |
| `docs/architecture/ai-gateway.md` | 凭据中介 + 额度 + 撤销（**要点记录，最后做**） | D8 |

以上均为**提案（草案）**，未经审核前不改动 `PRODUCT.md` / `ROADMAP.md` / `AGENTS.md`。
