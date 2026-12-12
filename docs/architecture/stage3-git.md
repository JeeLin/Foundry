# 代码区：Hub 管理的 Git 仓库与远端

> **状态**：草案，随 `docs/DESIGN-v0.11.md` 一并待审。未实施。
>
> 本文只讲**代码区**。内容区见 `stage3-asset.md`，能力授予见 `capability-grant.md`。
> 名词以 `DESIGN-v0.11.md` §2 为准：项目是容器，代码区是项目上的**可选能力**，不是形态。

---

## 1. 一句话

> **Hub 不实现 Git 协议；Hub 管理的是「一个本地裸仓库 + 若干远端 + 谁有权做什么 + 外部事实怎么变成任务证据」。**

对象格式、pack 传输、merge 算法全部交给 `git` 二进制。Hub 只做三件事：**决定权限**、**排队动作**、**把结果变成证据**。

---

## 2. 组成

```text
代码区（has_code = 1 时存在）
 ├─ Hub 裸仓库           <data_dir>/repos/<repo_id>.git      ← 唯一真相源
 ├─ 远端 0..N
 │    ├─ url
 │    ├─ 凭证（可空）
 │    └─ policy: pull | push | push_pull
 └─ 同步状态
      ├─ 每个远端的 last_fetched_sha
      └─ 分叉标记
```

**没有远端是正常状态**，不是残缺配置。

---

## 3. 表

```sql
project_repo
  repo_id PK, project_id UNIQUE, storage_path, default_branch, created_at

repo_remote
  remote_id PK, repo_id, name, url,
  policy            TEXT NOT NULL CHECK (policy IN ('pull','push','push_pull')),
  is_push_default   INTEGER NOT NULL DEFAULT 0,
  is_pull_default   INTEGER NOT NULL DEFAULT 0,
  last_fetched_sha  TEXT NULL,
  divergence        TEXT NULL,      -- NULL | 'diverged'
  created_at, updated_at,
  UNIQUE(repo_id, name)

repo_credential
  credential_id PK, repo_id, kind TEXT CHECK (kind IN ('basic','token','ssh_key')),
  username NULL, secret_ref NOT NULL, fingerprint TEXT NOT NULL, created_at

remote_credential
  remote_id, credential_id, PRIMARY KEY(remote_id, credential_id)

task_branch
  session_id PK, project_id, branch_name, base_sha, head_sha NULL,
  pushed_at NULL

git_outbox
  outbox_id PK, kind, project_id, session_id NULL,
  payload_json, idempotency_key UNIQUE, state, attempts, last_error, next_attempt_at

external_pr
  pr_id PK, project_id, session_id NULL, execution_id NULL,
  url, platform NULL, verified_by TEXT CHECK (verified_by IN ('manual','hub_outbox')),
  state TEXT CHECK (state IN ('unverified','open','merged','closed')),
  checks_state NULL, checked_at NULL, created_at
```

**不加外键**（沿用既有裁定），归属由业务层显式校验；`journal_mode=WAL` + `busy_timeout` 沿用。

**`is_push_default` / `is_pull_default` 唯一性**用部分唯一索引保证：

```sql
CREATE UNIQUE INDEX repo_remote_one_push_default
  ON repo_remote(repo_id) WHERE is_push_default = 1;
CREATE UNIQUE INDEX repo_remote_one_pull_default
  ON repo_remote(repo_id) WHERE is_pull_default = 1;
```

约束层面挡住「两个默认推送目标」，比在业务层兜底更可靠。

---

## 4. 凭证

### 4.1 存放

```text
<data_dir>/secrets/git/<credential_id>     -- 0600
<data_dir>/secrets/git/                    -- 0700
```

- `repo_credential.secret_ref` **只存文件名**，不存明文；
- API 响应只回 `fingerprint`（`sha256(secret)` 前 12 位），与设备指纹同一套口径；
- **secret 永不进日志、不进轨迹、不进 node、不进审计参数**。

### 4.2 使用

| 场景 | 注入方式 |
|---|---|
| 调平台 API | Hub 直接读文件，放进 `Authorization` 头 |
| `git fetch` / `git push` | 经环境变量注入子进程；**清空父进程的 `GIT_*` / `SSH_*`** |

`git` 子进程除 `current_dir` 外必须清空这些环境变量——这是既有审查维度（子进程须清父进程环境）的硬要求。

### 4.3 脱敏负样本

上线前必须有用例断言：错误响应、审计 `payload_json`、轨迹事件里**不出现** secret 的子串。

---

## 5. 三种策略的语义

### 5.1 `pull`（只拉）

```text
git fetch <remote>
  ├─ 快进可能 → 更新 default_branch 的本地 ref
  └─ 非快进   → 标记 divergence = 'diverged'，停下报原因
```

- **只更新 `default_branch`**，不动 `fd/*` 任务分支；
- 不自动 merge、不自动 rebase、**绝不 force**；
- 幂等：`last_fetched_sha` 相同则不重复落库、不重复触发下游。

### 5.2 `push`（只推）

```text
校验 head_sha 存在于 Hub 裸仓库
  → 不存在：拒绝（不做隐式 fetch）
  → 存在：推 <branch> 到远端
```

- **默认拒绝 force push**；显式 `force=true` 才允许，且必须记审计事件；
- 幂等键：`push:<remote_id>:<ref>:<head_sha>`。

### 5.3 `push_pull`（先拉后推）

```text
fetch → 检查分叉 → push
```

三步要么全做完，要么停在「已 fetch、未 push」并给出可读原因，**不留半推状态**。

---

## 6. 推送顺序（硬规则）

> **先把分支推到 Hub 裸仓库，再同步远端。**

反向（先推远端）会出现「上游有、Hub 没有」的不一致，一旦 Hub 崩溃就无法复现，违反「Hub 是唯一真相源」。

因此：

1. `push_branch` 失败 → 停在 `failed`，**不重试上游**；
2. 远端推送失败 → Hub 已有完整提交，可重放；
3. 任何时刻 `git_outbox` 的 `idempotency_key = <kind>:<execution_id>:<head_sha>`，同一次执行同一 sha 的重试幂等，换 sha 即新动作。

---

## 7. 任务分支

```text
branch_name = fd/<project_id>/<session_id>
```

- 基于远端 `default_branch`（或 `pull` 后的最新 sha）创建；
- 一次执行一个 head；重试产生新 head，**旧 head 仍可达**（不 force 覆盖）；
- 任务分支可以推、**不能合入 default_branch**——合并是人的动作，不在本层。

---

## 8. 分叉处理

### 8.1 默认：只报错

```text
divergence = 'diverged'
页面显示：上游 <sha> 与本地已分叉，需人工处理
建议命令：git fetch <remote> && git merge <remote>/<branch>
```

**网页端不提供 merge 按钮**，不自动合并。

### 8.2 可选：交给 agent（独立子任务，后期）

```text
检测到分叉
  → Hub 生成 sync_conflict 会话（自动填 prompt + done_when）
  → 派到持有该仓库绑定的设备
  → node 在 .worktrees/<session_id> 里做 merge/rebase
  → 回传 head_sha + diff
  → 强制人工验收（needs_human_acceptance = 1）
```

四条限制：

1. **agent 不能 push**——push 仍由 Hub 的 outbox 做；
2. `done_when.criteria` 必须机器可判，例如：
   - `git merge-base --is-ancestor <upstream_sha> HEAD`（上游已在历史里）
   - `git diff --quiet HEAD <expected_tree>`（冲突处改动被保留而非丢弃）
3. 失败停在该列，**不自动重派**（重试必须换条件）；
4. 页面同时保留「手动处理」入口，两条路并存。

---

## 9. 平台融合

### 9.1 配置复用

**平台 API 不另开配置页。** 一个远端如果是 `github` / `gitlab` 的 https 地址，且挂了凭证，则视为可用于平台 API。

判定失败的（比如 ssh 地址、无凭证、私建实例无法识别）→ 平台能力不可用，**界面不显示相关按钮**（不是灰按钮）。

### 9.2 issue 单向导入

```text
poll: GET /repos/{owner}/{repo}/issues?state=open&since=<cursor>
  → 跳过带 pull_request 字段的条目（GitHub 的 issue 列表含 PR）
  → 落 external_issue，标「待导入」
用户点导入 → 建 session（带 done_when），记 source
```

**不双向同步**：只允许「我们的结论写回去」（comment / close），不接受平台侧改标题 / 正文 / 标签反向改任务。

### 9.3 CI 当判据

```text
poll: GET /repos/{owner}/{repo}/commits/{sha}/check-runs
  → 归并三态：pending | success | failure
  → success 且其余 criteria 满足 → review
  → failure → 停在 failed，reason 写 check 名 + 链接
```

配置项只有 `poll_interval`（默认 60s，带 backoff）和 `max_polls`。**不接 webhook**——Hub 无入站端口。

### 9.4 回填外部 PR 链接

任一会话都可以挂一个外部 PR 链接（`external_pr`），与形态无关、与是否配远端无关。

| 规则 | 内容 |
|---|---|
| URL 校验 | **只校验形状**：`http(s)` 开头、可解析出 host、长度上限。**不做主机白名单**（用户已裁定） |
| 服务端行为 | **绝不 fetch**，除非该项目远端已登记且凭证可用 |
| 前端渲染 | `target="_blank"` + `rel="noopener noreferrer"`，旁边固定标注「外部链接，未验证」 |
| 轮询 | **只有登记了凭据才轮询**；否则永久显示「未验证 / Hub 未读取该 PR 状态」 |
| 判定 | `verified_by = 'manual'` **永不参与自动判定**，不进 `done_when`，最多可见于 `review` |
| 不做 | 不做「打开即抓取标题」这类便利功能——那正是把任意 URL 变成 SSRF 的入口 |

---

## 10. 形态闸门

`has_code = 0` 时，下列动作**拒绝并给可读原因**，不静默跳过：

| 动作 | `has_code=1` | `has_code=0` |
|---|---|---|
| `push_branch` | 允许 | 拒绝 |
| `create_pr` | 允许 | 拒绝 |
| `sync_remote` | 允许 | 拒绝 |
| `comment_issue` | 允许 | 允许（结论回写不依赖代码托管） |
| `poll_checks` | 允许 | 拒绝（不轮询、不参与自动判定）；`verified_by='manual'` 链接只作人工证据展示，永不参与 `done_when` 自动判定 |
| 回填 `external_pr` | 允许 | 允许 |

闸门在**动作入队前**判定一次；出队时不再重判——避免同一个动作在入队后因状态变化出现两种口径。

---

## 11. 端点（最小集）

```text
GET    /api/projects/{id}/repo              仓库状态（有无 / 默认分支 / 远端列表）
POST   /api/projects/{id}/repo              启用代码区（建空仓 or 绑已有远端 clone）
DELETE /api/projects/{id}/repo              关闭代码区（仅当无未推送提交，否则拒绝）

GET    /api/projects/{id}/remotes
POST   /api/projects/{id}/remotes
PATCH  /api/remotes/{remote_id}             改 url / policy / 凭证关联
DELETE /api/remotes/{remote_id}             解除远端（不动已有分支）

POST   /api/remotes/{remote_id}/fetch       手动拉取
POST   /api/remotes/{remote_id}/push        手动推送
GET    /api/projects/{id}/outbox            动作队列与失败原因（只读）

POST   /api/sessions/{id}/external-pr       回填 PR 链接
GET    /api/sessions/{id}/external-pr       读回填与 checks 状态
```

写操作全部进审计事件；凭证字段只接受 `credential_id`，**不接受明文 token 走这个端点**（明文只在 `POST /api/projects/{id}/credentials` 的请求体内出现一次，落盘后不可再读）。

---

## 12. 测试面

| 面 | 做法 |
|---|---|
| `git` 子进程 | 用 **fake `git` 脚本**（临时目录放进 `PATH`），断言参数与环境变量；真仓库只在一条 e2e 里跑 |
| 平台 API | 本地 HTTP stub，覆盖 401 / 403 / 404 / 409 / 422 / 429 / 超时 |
| outbox 幂等 | 同一 `idempotency_key` 并发入队只允许一个 `running` |
| 凭证泄漏 | 负样本：断言日志 / 审计 / 响应都不含 secret 子串 |
| 闸门 | 负样本：`has_code=0` 调 `push_branch`、`policy=pull` 调 `sync_remote` 必须被拒且给原因 |
| 默认唯一性 | 插第二个 `is_push_default=1` 必须被索引拒绝 |

> 注意：fake `git` 脚本要放临时目录，**唯一性由进程 id + 进程内自增保证**，不能拿「人能读懂的标签」当唯一键——并行跑门禁时会撞。

---

## 13. 分期

| 期 | 内容 | 交付事实 |
|---|---|---|
| **G1** | `project_repo` + 建空仓 / 绑远端 clone（页面能看分支与 HEAD） | 「Hub 真的管着代码」 |
| **G2** | 远端与凭证池 CRUD + fetch / push / 分叉检测（分叉只报错） | 「Hub 能接上游」 |
| **G3** | `task_branch` + node commit 回传 + Hub 侧 push + diff | 「任务产出回到项目」 |
| **G4** | 平台 API：PR / checks / issue 导入 | 「跟平台接起来」 |
| **G5** | `sync_conflict` 会话模板（agent 解分叉） | 增益项，可无限推迟 |

G1–G3 构成代码区的最小闭环；G4 才叫「融合」；G5 不是必须。

---

## 14. 明确不做

- **不用 libgit2**。理由与「不自研推理内核」同源：`git` 二进制已经在所有目标机器上，libgit2 只会在 submodule / hook / 大 pack 上产生第二套行为。
- **不做网页端 merge / rebase / force 按钮**（force 只能走显式 API + 审计）。
- **不做多形态**：代码区是布尔能力 `has_code`；一次性升级丢弃旧列，运行期没有形态字段。
- **不做双向 issue 同步**。
- **不接 webhook**（Hub 无入站端口）。
- **不做 `mirror` 角色**：第一版远端只分「默认推送目标 / 默认拉取目标」，不引入第三类镜像语义。
