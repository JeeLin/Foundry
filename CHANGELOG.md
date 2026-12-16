# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.11.3] - 2026-12-17

### Added

- Browser E2E now records the full authenticated page flow, including the resource-library entry through the bottom "More" menu and explicit handling of environment gaps as SKIP instead of false PASS.

### Changed

- The alignment baseline is pinned to the accepted v0.11.2 design boundary and acceptance report because both prototype directories were deliberately removed after v0.11.2.
- Product and development documents mark the interface-closure milestone complete; the release version is bumped to 0.11.3 across the Rust workspace and web package.

### Fixed

- Frontend route handling keeps legacy management hashes on the conversation page while requiring the resource-library UI to be reached through the real navigation control, preventing hash-only false positives in E2E checks.


## [0.11.2] - 2026-12-17

### Added

- Browser-driven E2E checks (`bun scripts/e2e-browse/run.mjs --base <URL>`) cover login landing, left-rail project navigation, inline device/agent inspection, conversation controls, and hash deep links. Flows report PASS/SKIP/FAIL honestly and never bake an IP or port into the script.
- Node uninstall scripts (`scripts/uninstall.sh`, `scripts/uninstall.ps1`) and Hub-served `/uninstall.sh` / `/uninstall.ps1` routes mirror the install paths; the join page explains that local uninstall does not delete the Hub device record.

### Changed

- Frontend information architecture now follows the approved prototype v2: persistent conversation/device/project navigation, three-column conversation workspace with a persistent right rail, inline device cards with agent states, and left-rail project selection opening a full-width five-state board.
- `fdnode join` normalizes page-origin URLs to the `/ws` endpoint and emits readable progress logs through connect, join acknowledgement, handshake, and device ID.
- Removed unused backend endpoints (`/api/home`, repo delete, remote delete/patch/fetch) and the obsolete home-page frontend implementation.
- Version bumped to 0.11.2; Rust workspace and web package versions match.

### Fixed

- Join no longer hangs when a page URL without `/ws` is copied into `fdnode join`, and it reports a concrete device ID on success.
- Projects without a code area no longer leak code-area 404 errors ("project not found") into the task board.
- Node version comparison no longer treats `0.10.x` as outdated by using floating-point semantics.
- Restored 100% line, branch, function, and statement coverage on the frontend after prototype alignment.

### Removed

- Both prototype directories (`docs/design-prototype/`, `docs/design-prototype-v2/`) after alignment acceptance; the temporary static server on port 8004 is stopped.

## [0.11.1] - 2026-12-16

### Changed

- 内部解耦：`crates/hub/src/git.rs`（2653 行）拆为 `engine`/`outbox`/`http` 三模块，`git.rs` 退化为模块声明与再导出层；`crates/node/src/lib.rs` 拆为 `probe`（扫描探针）与 `wire`（WS 会话与心跳）两模块；`crates/hub/src/http.rs` 测试外移为同目录独立测试文件（`#[cfg(test)] mod tests` 6697 行外移），路由注册与业务逻辑零改动；另窗口测试助手收敛为共享 `testsupport`（probe/wire 各 1 行调用，变异双红可证伪）。
- 版本升到 0.11.1；Rust 工作区与 Web 包版本一致，`Cargo.lock` 同步。

### Fixed

- 凭证 ID 秒级碰撞：`fd-credential-{now}` 秒级粒度使同秒双 POST 撞主键并误删首个秘密文件，改 `fd-credential-{now}-{seq}`（原子计数器后缀），前端契约不变。
- 导入残留：多轮审查发现的双份字面（lock poison 文案 7 处、Claude ACP URL 尾串 3 处、decode 信封校验双路）、根宽导出 `INITIALIZE_TIMEOUT` 及 `wire.rs` map_err 格式化单点均已收敛并经 rustfmt 与覆盖率门禁复核。


## [0.11.0] - 2026-12-14

### Added

- 代码区最小闭环：`has_code=1` 项目自动在 Hub 建裸仓库（`SCHEMA_VERSION 4→5`，创建项目即建仓），远端绑定（名称/URL/策略/凭证指纹）与凭证池（secret 只落 0600 文件、响应只回指纹、永不入日志/轨迹），单默认唯一索引。
- Hub Git 引擎与任务分支：`git init --bare`、分支基线（`default_branch_head`、任务分支自基线分叉）、先推 Hub 再同步远端（push/pull/push_pull 完整策略，先 pull 快进后 push）、分叉只报错并产出建议合并命令；diff 输出有界（分块读 + 截断标记）。
- Web 代码区：项目页远端绑定表单、凭证创建/删除、同步队列与失败提示；任务详情抽屉的 diff 区块、分支行与推送动作、分叉文案（已收敛单点常量）。
- 端到端脚本 `scripts/e2e-v011.sh`：建仓→绑远端→推分支→diff→人工合入全链路断言。

### Changed

- git 子进程环境清父进程 `GIT_*`/`SSH_*`（`scrubbed_git_env` 单点于 protocol）；任务分发经 bundle 传递基线对象；outbox 幂等键含内容（fetch 含时间戳，终身键消除）。
- 版本升到 0.11.0；Rust 工作区与 Web 包版本一致，`Cargo.lock` 同步。

### Fixed

- 修复 84 个里程碑 bug（5 轮审查、3 次打回后全绿）：worker/routes 零注册未接线、引擎根落 /tmp、running 行无超时回收、删凭证先删行留孤儿明文、push_pull 静默跳过、diff 全量读入截断失效等。
- Rust 与前端行覆盖率均为 100%（Rust 文本报告 753/753，前端全量 100%）。

### Added

- Code-area minimal loop: `has_code=1` projects auto-create a bare Hub repository (`SCHEMA_VERSION 4→5`, repository created with the project), remote binding (name/URL/policy/credential fingerprint) and a credential pool (secrets land only in 0600 files, responses return fingerprints only, never logged or traced), with a single-default unique index.
- Hub Git engine and task branches: `git init --bare`, branch baselines (`default_branch_head`, task branches forked from baseline), push-to-Hub-then-sync-remote (full push/pull/push_pull policies; fast-forward pull before push), divergence errors only (with a suggested merge command), and bounded diff output (chunked reads with a truncation marker).
- Web code area: remote-binding forms, credential create/delete, sync queue and failure hints on the project page; diff block, branch row and push action, plus the divergence notice (now single-sourced) in the task drawer.
- End-to-end script `scripts/e2e-v011.sh`: full-loop assertions from repo creation through remote binding, branch push, diff, to manual merge.

### Changed

- Git subprocess environments scrub parent `GIT_*`/`SSH_*` (`scrubbed_git_env` single-sourced in protocol); task dispatch carries baseline objects via bundle; outbox idempotency keys carry content (fetch keys include a timestamp; the lifetime key is eliminated).
- Version bumped to 0.11.0; Rust workspace and web package versions match and `Cargo.lock` is synchronized.

### Fixed

- Fixed 84 milestone bugs (five review rounds, three bounce-backs, then all green): unwired worker/routes registration, the `/tmp` engine root, unreclaimed `running` rows, orphan plaintext secrets from delete-order, silently skipped push_pull, and diff truncation defeated by full-buffer reads, among others.
- Rust and frontend line coverage both stand at 100% (Rust text report 753/753; frontend fully covered).

## [0.10.0] - 2026-12-12

### Added

- 项目与任务底座：项目布尔 `has_code` 代码开关与归档/还原，旧三形态（center/mirror/isolated）仅在一次性迁移时映射（`center→1`、`mirror`/`isolated→0`，未知值回滚），运行期不再保留 shape 投影。
- 任务 1:N 执行与六态：任务承载于 `session` 属性，支持固定目录绑定、能力硬过滤 + 负载排序调度、失败后换条件重试与 `done_when` 判据双轨（机器判据 + 人话，must 标「需人工验收」）。
- 资源库：provider / MCP / skill / agent_config CRUD 与凭证指纹（SHA-256 前 12 位），凭证只存指纹不落明文，目录 0700、文件 0600。
- 环境档与物化：项目级环境档、`workspace_config` 三态、启动前动作白名单，node 侧 `.foundry/profile.json` 物化与清理在失败时保留原始 reason/output。
- Web 项目页 / 任务看板最小闭环：导航三项、首页三栏与输入框、设置分区（设备/agent 迁入）、资源库与环境档页、`has_code` 开关与项目切换/归档/还原入口；三主题逐页截图验收（11 张）。

### Changed

- 协议与存储解耦：删除 `ProjectShape` 枚举与 shape 端点，新增会话状态常量；wire 废弃值直接拒绝。
- 首页单轨：旧首页双轨移除，仅保留 `use-app-home.ts` 单轨实现。
- 版本升到 0.10.0；Rust 工作区与 Web 包版本一致，`Cargo.lock` 同步。

### Fixed

- 修复 179 个里程碑 bug（4 轮审查、2 次打回后全绿）：删除 TOCTOU、凭据目录先建后 chmod 权限窗口、成功路径警告解析失败静默丢失、迁移只删列不搬值、CSS 未定义 token 静默失效等。
- 修复调度过滤为空时降级凑数问题：调度为空即停下说明，不自动回退。
- Rust 与前端行覆盖率均为 100%（Rust 719/719，前端全量 100%）。

### Added

- Project and task foundation: the project boolean `has_code` code toggle with archive/restore; the old three shapes (center/mirror/isolated) are mapped only during the one-time migration (`center→1`, `mirror`/`isolated→0`, unknown values roll back) and are no longer projected at runtime.
- Tasks carry 1:N executions with six states on `session` attributes: fixed-directory binding, capability hard-filtering with load ordering, retry with changed conditions after failure, and `done_when` criteria on two tracks (a machine check plus human-readable text, with `must` marked "needs manual acceptance").
- Resource library: provider / MCP / skill / agent_config CRUD with credential fingerprints (first 12 hex chars of SHA-256); credentials store fingerprints only, never plaintext, with directory 0700 and files 0600.
- Environment profiles and materialization: project-level profiles, a three-state `workspace_config`, a startup-action whitelist, and node-side `.foundry/profile.json` materialization that preserves the original reason/output on failure.
- Web minimal project/task loop: three navigation entries, the home page's three columns and input box, settings sections (devices/agents moved in), the resource library and environment-profile pages, and the `has_code` toggle with project switching and archive/restore; per-page screenshot acceptance across all three themes (11 shots).

### Changed

- Protocol/storage decoupling: the `ProjectShape` enum and shape endpoints are deleted and replaced with session-state constants; deprecated wire values are rejected outright.
- Single-track home page: the old dual-track home is removed; only the `use-app-home.ts` implementation remains.
- Version bumped to 0.10.0; the Rust workspace and web package versions match and `Cargo.lock` is synchronized.

### Fixed

- Fixed 179 milestone bugs (four review rounds, two bounce-backs, then all green): deleted the TOCTOU race, the credential-directory permission window (directory created before chmod), silently lost warnings on parse failure, the migration that dropped columns without carrying values, and CSS that silently failed on undefined tokens.
- Fixed scheduling degradation: when filtering yields nothing, scheduling stops and explains itself instead of falling back to a degraded match.
- Rust and frontend line coverage both stand at 100% (Rust 719/719, frontend fully covered).

## [0.9.0] - 2026-12-05

### Added

- node 自动更新：worker 从 Hub 下载新版本并按 SHA-256 校验后暂存，新版本经 supervisor 原子替换、健康检查通过后提交；失败按阶段回滚，更新阶段在设备页只读展示。
- supervisor/worker 进程模型：默认启动 supervisor（持有身份、负责替换和回滚），`FDNODE_WORKER=1` 启动 worker 连接 Hub；两者通过本地 `update-state.json` 传递健康信号，不借 Hub 中转权限或健康判据。
- 设备页新增 node 版本与更新阶段：Hub 从心跳 meta 读取 `node_version` / `update_phase`，前端以离散徽标展示，不编造进度百分比。
- ACP agent 启动参数：内置支持清单按 agent 注入启动参数（`dsh --profile acp`、`opencode acp`），Claude Code 改用需用户自装的 ACP 适配器；不支持的 agent 不伪装可用。
- 架构文档 `docs/architecture/node-update.md`：钉死下载校验、原子替换、阶段状态、健康判据、回滚预算与失败语义。

### Changed

- node 二进制名统一为 `fdnode`；安装脚本、服务定义、release 产物与页面文案同步，历史 CHANGELOG 条目保留当时名称。
- C8 门禁校验改以协议层 `NODE_UPDATE_SHA256_FROM_HEADER` 为唯一真值，合法夹具与四个负样本全部可证伪。
- 版本升到 0.9.0；Rust 工作区与 Web 包版本一致，`Cargo.lock` 同步。

### Fixed

- 修复 30 个里程碑 bug（6 轮审查全绿）：回滚预算先计当前失败再判终态、wire 阶段字符串统一走协议枚举、C8 负样本不再空转。
- 修复 ACP 扫描在三台机器上全部不可用的问题：`dsh` / `opencode` 裸启动不进入 ACP 模式，Claude 需要适配器；页面备注不再把内部错误原文当友好文案展示。
- 修复设备页 agent 扫描结果过长导致整页横向滚动：表格在自身容器内滚动，外层 grid/flex 允许收缩到 min-content 以下。
- 修复重命名设备后 ID 紧贴显示的问题：名称与 ID 分行，ID 弱化展示。
- Rust 覆盖率 17056/17056 = 100%，前端 382 测试 100% 覆盖。

### Added

- Automatic node updates: the worker downloads a new Hub build, verifies its SHA-256, and stages it; the supervisor atomically replaces the running binary, commits only after a local health check, and rolls back on failure. Update phases are shown read-only on the devices page.
- Supervisor/worker process model: the default process is the supervisor (identity, replacement, rollback); `FDNODE_WORKER=1` starts a worker connected to the Hub. Both use a local `update-state.json` for health handoff, with no Hub-mediated permission or health decision.
- Device page now shows node version and update phase: the Hub reads `node_version` / `update_phase` from heartbeat metadata, and the frontend renders them as discrete badges without inventing progress percentages.
- ACP launch arguments: the built-in support list passes required startup flags (`dsh --profile acp`, `opencode acp`); Claude Code uses a user-installed ACP adapter instead of pretending a native ACP mode.
- Architecture document `docs/architecture/node-update.md`: pins download verification, atomic replacement, phase state, health criteria, rollback budget, and failure semantics.

### Changed

- The node binary is named `fdnode`; install scripts, service definitions, release artifacts, and UI copy are aligned. Historical CHANGELOG entries keep their original names.
- C8 gate validation now uses `NODE_UPDATE_SHA256_FROM_HEADER` as the single source of truth; the legal fixture and all four negative samples are falsifiable.
- Version bumped to 0.9.0; the Rust workspace and web package versions match and `Cargo.lock` is synchronized.

### Fixed

- Fixed 30 milestone bugs across six review rounds: rollback budget counts the current failure before deciding the terminal state, wire phase strings go through the protocol enum, and C8 negative samples no longer spin without validating their target.
- Fixed ACP scanning being unusable on all three machines: bare `dsh` / `opencode` do not enter ACP mode and Claude requires an adapter; internal error text is no longer presented as a friendly note.
- Fixed page-level horizontal scrolling after long agent scan results: tables scroll within their container and outer grid/flex items can shrink below min-content.
- Fixed a renamed device showing its ID glued to the name: the ID is now on a separate, dimmed line.
- Rust coverage stands at 17056/17056 = 100%, and all 382 frontend tests pass at 100% coverage.

## [0.8.0] - 2026-12-04

### Added

- 会话导入：用 ACP `session/list` + `session/resume` 导入 agent 既有会话（只读列表、不读私有数据库、不回放历史消息），导入入口按 agent 能力三态门槛显示。
- 轨迹只读视图：查看导入会话的事件流（工具调用卡片五要素、错误事件可读原因），侧栏权限请求 UI 走本机应答。
- Hub 托管 node 二进制：`/api/node-binary` 端点与 Linux（amd64/arm64 musl）、Windows、macOS 全平台产物，release 构建 `hub-image-inputs` 摄入 `dist/node-binaries/`。
- 一键安装脚本：Linux/macOS `install.sh` 与 Windows `install.ps1`，从当前 Hub 下载并校验 `X-SHA256`，二进制名统一为 `fsnode`。

### Fixed

- 修复 27 个里程碑 bug（5 轮审查全绿）：导入/列表错误事件带真实 Hub session_id 经 ingress 校验可达用户；`import_session` 解码失败显式终止 agent 子进程；500 错误 body 端到端透传到前端。
- 一键安装命令由 `sh -s` 改为 `bash -s`（脚本 Bash-only，dash 下必失败）；Dockerfile chmod 精确匹配 `fsnode`/`fsnode.exe`。
- `hub-image-inputs` artifact 上传 `path: dist/` 与下载 `path: dist` 对齐，修复 build-image 校验必失败、release 链被阻断。
- Rust 覆盖率 14850/14850 = 100%，前端 370 测试 100% 覆盖。

### Added

- Session import: import an agent's existing sessions via ACP `session/list` + `session/resume` (list metadata is read-only, no private database reads, no history replay); the import entry is gated on the agent's capability three-state check.
- Read-only trace view: inspect an imported session's event stream (tool-call cards with all five elements, human-readable causes on error events); side-bar permission requests are answered locally.
- Hub-hosted node binaries: the `/api/node-binary` endpoint with all-platform artifacts for Linux (amd64/arm64 musl), Windows and macOS; the release build's `hub-image-inputs` ingests `dist/node-binaries/`.
- One-click install scripts: `install.sh` for Linux/macOS and `install.ps1` for Windows, downloading from the current Hub with `X-SHA256` verification; the binary name is unified as `fdnode`.

### Fixed

- Fixed 27 milestone bugs across five review rounds: import/list error events carry the real Hub `session_id` after ingress validation and reach the user; `import_session` decode failures explicitly terminate the agent child process; 500 error bodies surface end-to-end to the frontend.
- The one-click install command changes from `sh -s` to `bash -s` (the script is Bash-only and always fails under dash); the Dockerfile chmod matches `fdnode`/`fdnode.exe` precisely.
- The `hub-image-inputs` artifact's upload `path: dist/` and download `path: dist` are aligned, fixing the build-image verification failure that blocked the release chain.
- Rust coverage stands at 14850/14850 = 100%, and all 370 frontend tests pass at 100% coverage.

## [0.7.0] - 2026-12-04

### Added

- 会话与对话：接入 ACP session/new / session/prompt / session/cancel 方法投影、protocol 会话命令帧、Hub 会话 API（新建 / 提示 / 取消 / 关闭 / 事件流）、SQLite 会话与事件落库。
- 对话页接线：真实会话新建、按 after=seq 800ms 轮询增量、Enter 发送 / Shift+Enter 换行 / IME 拦截、工具调用卡片五要素（名称 / 输入 / 输出 / 耗时 / 成败，耗时缺失显示「—」）。
- 多节点精确路由：新建会话带 node_id，Hub 按 (node_id, agent_id) 定节点，排队失败补偿删除孤儿会话。
- 登录页优化：密码显隐切换（复用 PasswordToggle）、回车提交提示、带边框 alert 错误块、首次设置 token 引导单一来源、简化卡片品牌重复。

### Changed

- 权限确认走本机注入策略，default_policy 的 optionId 用字符串 ID；取消是 notification 不编造响应。
- 新建会话表单在无 agent 时隐藏并引导去设备概览；对话空态文案单一指向接入。
- 增量拉取由 WebSocket 改为 HTTP 轮询（用户裁定：单用户自托管下复用 cookie 鉴权，/ws 为 node 专用通道）。

### Fixed

- 修复 68 个审查 bug（含 v0.6.0 CI Windows test-desktop 20 分钟超时阻断 release）。
- mise run cli 参数原样透传给 fdcli，热更新拆为独立 cli-watch。
- Rust 覆盖率 12697/12697 = 100%，前端 337 测试 100% 覆盖。

### Added

- Sessions and conversation: ACP `session/new` / `session/prompt` / `session/cancel` method projections, protocol session command frames, Hub session API (create / prompt / cancel / close / event stream), SQLite session and event persistence.
- Conversation page wiring: real session creation, incremental polling every 800 ms via `after=seq`, Enter to send / Shift+Enter for newline / IME interception, tool-call cards with all five elements (name / input / output / duration / outcome; a missing duration shows "—").
- Precise multi-node routing: new sessions carry `node_id`, Hub routes by `(node_id, agent_id)`, orphaned sessions are compensating-deleted if queueing fails.
- Login page improvements: password visibility toggle (reusing `PasswordToggle`), Enter-to-submit hint, bordered alert error block, single source for first-run token guidance, simplified repeated branding on the card.

### Changed

- Permission confirmation goes through a local injection policy; `default_policy`'s `optionId` uses a string ID; cancel is a notification and does not fabricate a response.
- The new-session form hides and points to the device overview when no agent exists; the conversation empty-state copy points only to device onboarding.
- Incremental fetch changes from WebSocket to HTTP polling (user decision: single-user self-host reuses cookie auth, `/ws` is reserved for node traffic).

### Fixed

- Fixed 68 review bugs (including the v0.6.0 CI Windows test-desktop 20-minute timeout that blocked release).
- `mise run cli` passes arguments through to the node binary verbatim; hot reload is split into a separate `cli-watch` task.
- Rust coverage stands at 12697/12697 = 100%, and all 337 frontend tests pass at 100% coverage.

## [0.6.0] - 2026-12-03

### Added

- 设计语言 v2：15 个颜色 token 配齐黑暗 / 明亮 / 护眼三主题，字体、间距、圆角、布局与动效 token 全量落地；`tokens.test.ts` 强制「文档 token ⊆ CSS 定义」「三主题覆盖同一组颜色 token」「组件无裸色值」三向校验。
- 主题模块：固定深色默认值（用户裁定，不跟随系统）、`localStorage` 持久化（键 `fd-theme`）、`<head>` 内联脚本在首帧前应用以消除闪烁；侧栏底部三主题分段按钮带 `aria-pressed`。
- 应用骨架：三段式侧栏（场景组「对话 / agent」+ 设备组「设备 / 接入设备」沉底），`g d`/`g c`/`g a`/`g j` 跳转与 `?` 帮助层（焦点陷阱、背景 inert、Esc 关闭）；登录落点固定设备页。
- 对话工作区：等宽事件流 + `ToolCallCard` 五要素（工具名 / 输入 / 输出 / 耗时 / 成败），耗时缺失显示 `—` 不伪造，未知事件保留 `kind`；只读发送面，不伪造本地消息。
- 设备概览 + agent 详情：设备行内 agent 条带（按 `node_id` 过滤），详情页七项事实表与 `node_id + agent_id` 重扫；全量 agent 页每行「重扫」按行 `node_id` 而非作用域标签派发。
- 接入设备正式页：`AccessPanel` 迁入并删除原组件，一次性 token 生成 / 撤销与两条 `fdcli join` 命令同页呈现。

### Changed

- 用户可见文案收敛到 `src/text.ts`，HTTP 状态码与主题存储键改为具名常量单一来源；导航配置改为 `Record<PageKey, …>` 穷尽映射，消除重复的模板块。
- 默认主题由「跟随系统」改为固定深色（用户裁定 2026-12-02），三主题可手动切换。

### Fixed

- Windows 测试夹具跨平台化：`.cmd` 脚本 + POSIX body 到 cmd 的纯函数翻译（`cat`/单引号/`sleep` 转换），消除 tag 流水线 `test-desktop (windows-msvc)` 的 9 个失败用例，且不以 `cfg(windows)` 跳过。
- 发布流水线恢复：checkout ref 收敛到 workflow 级 `RELEASE_TAG` 唯一真相源、修正 `gh release edit` 的 flag 用法、C7 校验 env 间接 ref 必须解析到发布 tag；GitHub Actions 不再依赖 `mise`（覆盖率门禁直接调用 CI 安装的 `cargo llvm-cov`）。
- 5 轮审查共 64 条 Bugs 全部验证通过，含 stale in-flight 回写缺 epoch 守卫、会话态复位不对称、帮助层无焦点陷阱、cwd 负样本假绿与无效断言。
- Rust 与前端行覆盖率维持 100%：`cov-gate` 输出 9224/9224，前端 299 测试全绿；`cov-gate` 每轮确定性清理插桩目录，消除脏 target 幻影零计数。

### Added

- Design language v2: 15 color tokens across dark / light / eye themes, with the full typography, spacing, radius, layout and motion token set; `tokens.test.ts` enforces three-way consistency (documented tokens ⊆ CSS, all themes cover the same color tokens, no bare colors in components).
- Theme module: fixed dark default (user decision, no OS follow-through), `localStorage` persistence (key `fd-theme`), and an inline `<head>` script applying the theme before first paint; three segmented theme buttons with `aria-pressed` in the sidebar footer.
- App shell: three-section sidebar (scenes "conversation / agents" plus a bottom "devices / join" group), `g d`/`g c`/`g a`/`g j` navigation and a `?` help layer (focus trap, background inert, Esc to close); login lands on the device page.
- Conversation workspace: monospace event stream plus `ToolCallCard` with all five elements (name / input / output / duration / outcome); missing duration renders `—` rather than a fabricated value, unknown kinds retain their `kind`; read-only send surface with no fake local messages.
- Device overview and agent detail: inline per-device agent strip (filtered by `node_id`), a seven-field detail table with `node_id + agent_id` rescan; the all-agents page dispatches each row's "rescan" by that row's `node_id`, not the scope label.
- Dedicated join-device page: `AccessPanel` migrated in and the old component removed; one-time token create / revoke and both `fdcli join` commands on one page.

### Changed

- User-visible copy converges in `src/text.ts`; HTTP status codes and the theme storage key become named single-source constants; navigation config uses an exhaustive `Record<PageKey, …>` mapping, removing duplicated template blocks.
- Default theme changes from "follow system" to fixed dark (user decision 2026-12-02), with manual switching across all three themes.

### Fixed

- Windows test fixtures made cross-platform: `.cmd` scripts plus a pure POSIX-to-cmd body translation (`cat` / single quotes / `sleep`), removing the 9 `test-desktop (windows-msvc)` failures in the tag pipeline without `cfg(windows)` skips.
- Release pipeline restored: checkout ref converges on the workflow-level `RELEASE_TAG` single source, `gh release edit` flag usage corrected, and C7 validates that an env-indirect ref resolves to the release tag; GitHub Actions no longer depends on `mise` (coverage gate calls the CI-installed `cargo llvm-cov` directly).
- All 64 Bugs across five review rounds are verified fixed, including stale in-flight writes missing the epoch guard, asymmetric session cleanup, the help layer's missing focus trap, cwd negative-sample false greens, and invalid assertions.
- Rust and frontend line coverage stay at 100%: `cov-gate` reports 9224/9224 and all 299 frontend tests pass; `cov-gate` deterministically clears its instrumentation directory each run to eliminate phantom zero-count lines from a stale target.

## [0.5.0] - 2026-12-02

### Added

- 对外接入：Hub 支持 `0.0.0.0` 绑定；非回环 + 明文 HTTP 时 stderr 与页面同时显示常驻告警，TLS 由外部反代承担。
- 一次性 join token：`Join`/`JoinAck` 独立准入帧、token 只存 SHA-256、页面生成/列出/撤销；`fdcli join --hub <url> --token <t>` 保存配置后自动首连准入。
- 单用户首设令牌写入数据目录 `setup-token.txt`（0600，双行日志，设完密码即删；文件被删后自动轮换）。
- 发布流程：单一 `.github/workflows/release.yml` 由 tag `v*` / `workflow_dispatch` 触发；gate 通过后构建 Linux musl `fdhub`/`fdcli` 与 Windows/macOS `fdcli`，上传 Release、SHA256SUMS，并更新已有 Release body。
- 仓库门禁新增 C7：校验唯一 workflow、tag 触发、gate 与 `mise.toml` 对齐、checkout ref、工具链来源、Release body、fd 命名与 stale token。

### Changed

- `ci.yml` 删除，普通 push / PR 不再触发远端全量门禁；本地 `mise run ci` 仍是开发唯一守卫。
- `protocol` 默认 bind 由 `127.0.0.1:8080` 改为 `0.0.0.0:8080`，外部 TLS 仍是部署前置条件。
- Hub 二进制显式命名为 `fdhub`，与 `fdcli` 一起纳入发布产物。

### Fixed

- 6 轮审查共 31 条 Bugs 全部验证通过，含 JoinAck wire 标签、setup-token 可读窗口、发布工具链漂移、Release body 不更新、C7 负样本假绿与无效断言。
- Rust 与前端行覆盖率维持 100%；`cov-gate` 输出 9185/9185，前端 171/171 测试全绿。

### Added

- External access: Hub supports `0.0.0.0` binding with persistent stderr and in-page warnings when plain HTTP is exposed; TLS is delegated to an external reverse proxy.
- One-time join tokens: dedicated `Join`/`JoinAck` admission frames, SHA-256-only storage, page-based create/list/revoke, and `fdcli join --hub <url> --token <t>` configuration for first-connection admission.
- Single-user setup token: written to `<data-dir>/setup-token.txt` with mode 0600, logged in two lines, deleted after password setup, and rotated when the plaintext file is removed before setup.
- Release workflow: one `.github/workflows/release.yml` triggered by `v*` tags or `workflow_dispatch`; after gates it builds Linux musl `fdhub`/`fdcli` and Windows/macOS `fdcli`, uploads assets plus SHA256SUMS, and refreshes an existing Release body.
- Repository gate C7 validates the single workflow, tag-only trigger, gate/`mise.toml` alignment, pinned checkout ref, toolchain source, Release body, fd naming, and stale-token policy.

### Changed

- `ci.yml` is removed; ordinary pushes and pull requests no longer trigger the full remote pipeline. Local `mise run ci` remains the development gate.
- `protocol` default bind changes from `127.0.0.1:8080` to `0.0.0.0:8080`; external TLS remains a deployment prerequisite.
- The Hub binary is explicitly named `fdhub` and published alongside `fdcli`.

### Fixed

- All 31 Bugs across six review rounds are verified fixed, including the JoinAck wire tag, readable setup-token window, release toolchain drift, stale Release body, C7 false-green negative samples, and invalid assertions.
- Rust and frontend line coverage stay at 100%: `cov-gate` reports 9185/9185 and all 171 frontend tests pass.

## [0.4.0] - 2026-11-30

### Added

- agent 扫描三态：新建 `crates/acp` 作为 ACP schema 的唯一投影点（字段照抄 ACP、扩展带 `fd_`），node 侧以 2 秒总预算同时覆盖 `initialize` 写入、首行读取与子进程 wait，把每个 agent 判成「没找到 / 起不来 / 能用」，扫描子进程用环境白名单启动。
- agent 数据链路：`agent_scan` 表按 `(node_id, agent_id)` 落库，node 在主循环内消费 Hub 下发的 `ScanAgents` 并回 `AgentScanReport`，Hub 验签后入库，`GET /api/agents` 与 `POST /api/agents/rescan` 供页面读取与重扫，支持手填 bin 走自定义路径。
- 设备改名：`device.display_name` 列（旧库用 `ALTER TABLE` 就地迁移），`POST /api/devices/{node_id}/name` 改名接口，设备重连时保留用户设定的名字，改名不影响 node_id 与指纹。
- 页面级设计与导航：`PageShell` 提供顶栏全局动作（刷新 / 改密 / 登出）与左侧四页导航（设备 / agent / 会话 / 轨迹），工作台改为满宽 app frame、顶栏贴顶、主区独立滚动；agent 为独立页面，会话与轨迹为明确文案的骨架页；设备 / agent / 会话三类页面用不同强调色区分。
- 归属关系可见：agent 列表首列显示「归属设备」，设备行新增 `agent` 列显示 `<N> 个 · 可用 <R>`，不展开面板即可判断该设备有无可用 agent。
- 工程入口：`mise` 增加 cli / cli-scan 任务（长驻 fdcli 走 cargo watch 热更新），`RenameDeviceRequest` 与前端 `renameDevice` API 打通。

### Fixed

- agent 扫描签名的字段边界可被伪造：`canonical_optional_string` 改为 `N` / `S<字节长度>:<值>` 编码，`None` 与 `Some("")` 不再等价，值内嵌 `|` 也不会造成歧义。
- 旧数据库升级失败：`migrate()` 用 `PRAGMA table_info(device)` 探测并补 `display_name` 列，v0.3.0 旧库可直接升级，不再报 `no such column: display_name`。
- `initialize` 探测被 `child.wait()` 卡死：读与 wait 共享同一 2 秒预算，写入失败会先 terminate 再回收子进程，慢启动的二进制不再拖住扫描。
- Hub 重扫命令此前无人消费：node 主循环现在真正接收并响应 `ScanAgents`，在线设备的重新扫描才会落到数据库。
- 扫描子进程环境泄漏：改为白名单透传（`PATH` / `HOME` / `LANG` / `LC_*` / `TERM` / `TMPDIR`），宿主环境的 `*_TOKEN` 等凭据不再传给被探测的二进制。
- 改名反馈会遮住设备表格：反馈提示改为独立 `v-if`，表格不再从 DOM 消失。
- 界面显示问题：修复已登录工作台被压窄、顶栏上方大片空白（登录态不再垂直居中），以及 agent 跨设备列表分不清归属。
- 5 轮审查共 37 条 Bugs 全部验证通过，含文档漂移（数字列清单、外壳布局描述、改密表单位置）、页面强调色缺可失败测试、`PagePlaceholder` 恒真断言、`2px` 边框硬编码收敛为 `--fd-accent-border-width`。

### Added

- Three-state agent scanning: new `crates/acp` crate is the single ACP schema projection point (field names copied from ACP, extensions prefixed `fd_`); the node side spends one 2-second budget covering the `initialize` write, the first output line, and `child.wait()`, classifying each agent as missing / unavailable / ready, and spawns probe processes with an environment allowlist.
- Agent data path: `agent_scan` rows are keyed by `(node_id, agent_id)`; the node consumes Hub `ScanAgents` commands in its session loop and answers with `AgentScanReport`; the Hub verifies signatures before persisting, and `GET /api/agents` plus `POST /api/agents/rescan` drive the page, including manual bin overrides.
- Device renaming: `device.display_name` column (migrated in place with `ALTER TABLE` for old databases), `POST /api/devices/{node_id}/name`, user-assigned names preserved across reconnects, and renaming never touches node_id or fingerprints.
- Page-level design and navigation: `PageShell` owns a topbar action group (refresh / change password / logout) and a four-page left navigation (devices / agents / sessions / trace); the signed-in workspace became a full-width app frame with a pinned topbar and an independently scrolling main area; agents get their own page while sessions and trace are explicit placeholder pages, and the three page kinds use distinct accent colours.
- Visible ownership: the agent table leads with an owning-device column, and device rows show `<N> 个 · 可用 <R>` so availability is readable without expanding a panel.
- Tooling entries: new `mise` cli / cli-scan tasks (the long-running fdcli uses cargo watch), plus the `RenameDeviceRequest` payload and the frontend `renameDevice` API.

### Fixed

- Forgeable field boundaries in agent-scan signatures: `canonical_optional_string` now encodes `N` or `S<byte-length>:<value>`, so `None` differs from `Some("")` and embedded `|` cannot shift field boundaries.
- Old-database upgrade failure: `migrate()` inspects `PRAGMA table_info(device)` and adds `display_name`, so v0.3.0 databases upgrade in place instead of failing with `no such column: display_name`.
- `initialize` probing could hang in `child.wait()`: reads and the wait now share the same 2-second budget, write failures terminate and reap the child first, and slow-starting binaries no longer stall a scan.
- Hub rescan commands had no consumer: the node session loop now receives and answers `ScanAgents`, so rescanning an online device actually reaches the database.
- Probe environment leakage: only an allowlist (`PATH` / `HOME` / `LANG` / `LC_*` / `TERM` / `TMPDIR`) is passed through; host credentials such as `*_TOKEN` never reach the probed binary.
- Rename feedback hid the device table: the banner is now an independent `v-if`, so the table stays in the DOM.
- Layout defects: the signed-in workspace no longer collapses into a narrow centred column with a dead band above the topbar (the login view is no longer vertically centred), and the cross-device agent list now shows ownership.
- All 37 Bugs across 5 review rounds verified fixed, including doc drift (numeric-column list, shell layout description, password form placement), untestable page-accent classes, a tautological `PagePlaceholder` assertion, and the `2px` border hardcode collapsed into `--fd-accent-border-width`.


## [0.3.0] - 2026-11-29

### Added

- 可视化基础：深色等宽、高信息密度的设计语言最小集（`--fd-*` token、按钮/输入/表格/卡片/状态点组件样式），键盘优先，能力缺失不渲染。
- 单用户登录：密码 + HttpOnly/Strict cookie，首次启动 setup token 一次性初始化、重启不重签，改密与登出，失败 5 次锁定 60 秒。
- 设备列表页：登录态探测（全新库进 setup、已配置进 login）、真实 `/api/devices` 数据、在线状态（DB 状态 + 心跳新鲜度）、加载/空/错误态与重试、会话过期自动回登录面板。
- Hub HTTP 服务：单回环端口同时承载 HTTP API、静态资源嵌入、SPA fallback 与节点 WebSocket，未知 `/api/*` 返回 404 JSON，body/帧长/超时限额。
- 质量门禁维持 Rust 与前端 100% 行覆盖；`scripts/check.sh` C2 扫描器补剥字符字面量，避免 `cfg(test)` 块被误判。

### Fixed

- 14 轮审查共 81 条 Bugs 全部验证通过，涵盖 setup token 幂等、登录限流、在线状态单一真相源、测试自证与文档锚点漂移等。

### Added

- Visualization foundation: a dark, monospace, high-density design-language minimum (`--fd-*` tokens; button/input/table/card/status-dot styles), keyboard-first with missing capabilities hidden rather than disabled.
- Single-user login: password plus an HttpOnly/Strict cookie, one-shot setup-token initialization that never rotates on restart, password change and logout, and a 60-second lockout after five failed attempts.
- Device list page: initialization probe (fresh hub to setup, configured hub to login), real `/api/devices` data, online status from DB state plus heartbeat freshness, loading/empty/error states with retry, and automatic return to login on session expiry.
- Hub HTTP service: one loopback port serves the HTTP API, embedded static assets, SPA fallback, and node WebSocket; unknown `/api/*` returns 404 JSON with body/frame/timeout limits.
- Quality gates keep Rust and frontend at 100% line coverage; `scripts/check.sh` C2 now strips character literals so `cfg(test)` blocks are not mis-scanned.

### Fixed

- All 81 Bugs across 14 review rounds verified fixed, covering setup-token idempotency, login rate limiting, a single source of truth for online status, self-proving tests, and fragile doc anchors.

## [0.2.0] - 2026-11-27

### Added

- 设备接入后端闭环：node 用 ed25519 设备密钥对主动外联 Hub，hello 握手验签登记、心跳保活、断线置 offline，SQLite 四表落库（WAL + busy_timeout）。
- 线上协议与身份：`HelloPacket` / `HeartbeatPacket` 携带公钥与签名，Hub 从公钥重派生 node_id / fingerprint，拒绝伪造、篡改、未登记的 heartbeat；canonical 字符串用 `len|value` 消除数组边界歧义。
- 可靠握手：私钥 0600 持久化并 flush/sync；HelloAck 类型解码 + 5 秒超时等待；Hub 仅允许回环 bind，默认端点 `protocol::DEFAULT_HUB_BIND` 单一真相源。
- 质量门禁：`scripts/cov-gate.sh` 改用 text 行级报告（绕开 cargo-llvm-cov summary counter 与自身行级数据不一致），clean fail-closed；新增 `crates/test-support` 共享 TempDb。

### Fixed

- 覆盖并修复首轮审查的 4 个 🔴（私钥持久化、heartbeat 验签、指纹保留、ack 超时）及后续多轮审查发现，共 39 条 Bugs 全部验证通过。
- heartbeat 的 `last_heartbeat` 写入 Hub 接收时间而非客户端签名时间，防止历史心跳重放刷新在线状态。

### Added

- Device ingress backend loop: nodes proactively connect outward to the Hub using an ed25519 device key pair; hello handshakes are signature-verified on enrollment, heartbeats keep the device online, disconnects mark it offline, and four SQLite tables persist state (WAL + busy_timeout).
- Wire protocol and identity: `HelloPacket` / `HeartbeatPacket` carry the public key and signature; the Hub re-derives node_id / fingerprint from the public key and rejects forged, tampered, or unregistered heartbeats; canonical strings use `len|value` encoding to remove array-boundary ambiguity.
- Reliable handshake: private keys are persisted with 0600 permissions plus flush/sync; HelloAck uses typed decoding with a 5-second timeout; the Hub permits only loopback binding, with `protocol::DEFAULT_HUB_BIND` as the single source of truth for the default endpoint.
- Quality gates: `scripts/cov-gate.sh` now uses the text line-level report (working around cargo-llvm-cov summary counters disagreeing with its own line-level data) and fails closed on clean; added `crates/test-support` with a shared TempDb.

### Fixed

- Addressed the four 🔴 findings from the first review round (key persistence, heartbeat signature verification, fingerprint preservation, ack timeout) plus findings from later rounds; all 39 Bugs were verified fixed.
- Heartbeat `last_heartbeat` now records the Hub's receive time instead of the client's signed timestamp, preventing replayed heartbeats from refreshing online status.

## [0.1.0] - 2026-11-27

### Added

- Rust workspace：单 crate `hub` 骨架，`build.rs` 把前端 dist 编译期嵌入二进制并提供 `index_html()` / `asset(path)` 查询接口。
- Vue 3 + Bun 前端工程骨架：Vite 开发服务（bind `0.0.0.0:3002`）、`/api` `/healthz` `/ws` 代理与 `/login` `/setup` GET/HEAD bypass（热更新不被旧 dist 顶掉）；Hub 代理地址单一真相源 `packages/web/dev-hub.config.json`，Hub 自身只绑回环。此版本只包含工程骨架和开发代理，不包含完整页面设计、组件规范或页面原型。
- 质量门禁：`mise.toml`、`scripts/check.sh`（C1-C6 + 负样本自检）、`.github/workflows/ci.yml`；Rust 与前端行覆盖率均 100%，逐项记录命令/阈值/实际值。
- 工具链：`mise [tools]` 固定 `rust=1.99.0` / `bun=latest` / `node=24`，本地与 CI 同一份配置。
- 文档：五阶段路线、阶段 0 技术/前端设计、单用户流程审核约定。

### Changed

- AgentFleet 从旧 `main` 独立为新孤儿分支 `develop`，产品按五阶段重写，不继承旧文档/约束编号/代码。
- 飞书定位为阶段 3 通知通道（收件箱是唯一数据源），agent 资源访问留到阶段 4 REX。

### Added

- Rust workspace: single-crate `hub` skeleton; `build.rs` embeds the frontend dist into the binary at compile time and exposes `index_html()` / `asset(path)` lookups.
- Vue 3 + Bun frontend engineering skeleton: Vite dev server (bind `0.0.0.0:3002`), proxies for `/api` `/healthz` `/ws`, and GET/HEAD bypass for `/login` `/setup` so HMR is not shadowed by a stale dist; `packages/web/dev-hub.config.json` is the single source of truth for the proxied Hub address, while the Hub itself binds only on loopback. This version included only the engineering skeleton and development proxy, not the full page design, component specification, or page prototypes.
- Quality gates: `mise.toml`, `scripts/check.sh` (C1-C6 + negative self-tests), and `.github/workflows/ci.yml`; 100% line coverage for both Rust and frontend, with command / threshold / actual value recorded per gate.
- Toolchain: `mise [tools]` pins `rust=1.99.0` / `bun=latest` / `node=24`, sharing one configuration locally and in CI.
- Docs: five-stage roadmap, stage-0 technical and frontend design, and the single-user workflow review convention.

### Changed

- AgentFleet was split from the old `main` into a new orphan branch `develop`; the product was rewritten around the five stages, inheriting no old documents, constraint numbering, or code.
- Feishu is scoped as a stage-3 notification channel (the inbox remains the single source of truth); agent access to Feishu resources is deferred to stage-4 REX.
