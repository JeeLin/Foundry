# DEVELOPMENT.md

开发规划：里程碑列表与承接关系。当前从 v0.1.0「骨架与门禁」开始，后续里程碑按阶段路线逐步追加。

## 规划依据

- 阶段顺序与验收：`docs/ROADMAP.md`
- 产品边界：`docs/PRODUCT.md`
- 阶段 0 技术设计：`docs/architecture/stage0.md`（后端）、`stage0-frontend.md`（页面）、`design-language.md`（待做）

## 约束（规划时必须带入）

- 只有方案审核需要人工确认（里程碑规划、设计核对结论）；其余步骤按流程自动推进，不逐步等待。
- 行覆盖率门槛 **100%**。
- 设计语言与组件样式尚未设计，相关页面实现前需先完成 `design-language.md`。
- 所有 Rust 依赖收敛到根 `Cargo.toml` 的 `[workspace.dependencies]`，子 crate 一律 `xxx.workspace = true`。
- 生产代码禁 `unwrap` / `expect` / `panic!` / 裸切片 / `let _ =` 吞错；非必要不使用 `panic` 等会直接退出的代码，错误向上传递并给可读原因（测试断言除外）。
- 工具链版本由 `mise.toml [tools]` 固定（`rust=1.99.0`、`bun=latest`、`node=24`）；本地与 CI 使用同一份配置，避免覆盖率与 clippy 结果跨工具链漂移。

## 里程碑划分

### v0.1.0 骨架与门禁 ✅ 已完成
- **核心功能**：Rust workspace + Vue3/Bun 前端工程能跑起来，100% 覆盖率与逐项 CI 门禁就位
- **子任务预估**：4 个（workspace/Cargo、mise + check.sh、前端工程、最小冒烟测试与覆盖率）
- **依赖**：无
- **版本类型**：minor
- **版本号**：v0.1.0

### v0.2.0 设备接入 ✅ 已完成
- **核心功能**：node 用设备密钥对主动外联接入 Hub，hello 握手 + 心跳 + SQLite 四表落地，设备身份与在线状态入库（本里程碑为后端闭环，页面展示留到下一里程碑）
- **子任务预估**：4 个（SQLite 四表与 WAL/busy_timeout、Hub↔node 协议与连接分层、设备密钥对与 hello 握手指纹校验、心跳与在线状态）
- **依赖**：v0.1.0 骨架与门禁
- **版本类型**：minor
- **版本号**：v0.2.0

### v0.3.0 可视化基础 ✅ 已完成
- **核心功能**：把已有的设备接入数据用页面呈现出来，并建立设计语言与组件最小集；包含单用户登录、设计语言最小集、设备列表页与在线状态。本里程碑只做"看得见设备"，不做 agent 扫描页、会话与对话（这些留到后续里程碑）。
- **子任务预估**：4 个（设计语言最小集、单用户登录密码+cookie、设备列表 API+页面、hub 静态嵌入与端到端联调）
- **依赖**：v0.2.0 设备接入
- **版本类型**：minor
- **版本号**：v0.3.0
- **缺陷池 bug**：0 个

## 能力 → 里程碑映射

（规划后逐条填写，PRODUCT.md 每项功能必须有里程碑承接，反之亦然）

### v0.4.0 Agent 接入与页面 ✅ 已完成
- **核心功能**：把已接入设备上的 ACP agent 扫出来并显示，支持手填 bin 后重扫，2 秒 `initialize` 握手把每个 agent 判成「没找到 / 起不来 / 能用」三态；页面只显示可用状态，不代装、不查环境、不升级。
- **子任务预估**：5 个（agent 扫描数据模型与三态协议、node 侧 ACP 扫描/`initialize` 探测、Hub agent 状态入表与 API、agent 列表页与手填 bin 交互、端到端联调与测试覆盖）
- **依赖**：v0.3.0 可视化基础
- **版本类型**：minor
- **版本号**：v0.4.0
- **缺陷池 bug**：0 个


### v0.5.0 对外接入与发布 ✅ 已完成
- **核心功能**：让 Hub 能部署在自己的服务器上被外部设备接入——join token 一次性准入、Hub 显式绑定 `0.0.0.0`（TLS 由外部反代承担，Hub 自己不做 TLS；非回环 + 明文访问时页面常驻告警）、页面生成/撤销 token、首设令牌写入数据目录 `setup-token.txt`（0600，设完密码即删）；同时把发布改为 tag 推送触发唯一远端 workflow，产出可下载的二进制。
- **子任务预估**：5 个（join token 存取与 Join/JoinAck 帧、node 首次接入流程与密钥身份、Hub 绑定与明文告警、token 管理 API 与页面、发布工作流与产物）
- **依赖**：v0.4.0 Agent 接入与页面
- **版本类型**：minor
- **版本号**：v0.5.0
- **缺陷池 bug**：0 个（`docs/BUGS.md` 不存在，缺陷池为空）

### v0.6.0 前端设计 ✅ 已完成
- **核心功能**：按使用场景重做前端，并补全设计语言——场景驱动的 4 个页面结构（对话工作区 / 设备概览 / 接入设备 / agent 详情）、完整 `design-language.md` v2（颜色 / 字体 / 间距 / 组件全量）、**三套主题可切换：明亮 / 护眼 / 黑暗**（默认固定深色——用户 2026-12-02 裁定，深色优先是产品基调，不跟随系统 `prefers-color-scheme`；手动选择后覆盖并持久化到 `localStorage`；每页须在三套主题下验收）。
- **子任务预估**：6 个（design-language v2 token 全量落地、三主题切换与持久化、应用骨架与侧栏结构、对话工作区页、设备概览 + agent 详情页、接入设备正式页）
- **依赖**：v0.5.0 对外接入与发布（接入页需要真实 join token 数据流）
- **版本类型**：minor
- **版本号**：v0.6.0
- **缺陷池 bug**：2 个（Windows 测试夹具跨平台化（🔴）、tag 发布流水线 Test-desktop 阻断发布（🔴）——已由本步骤逐条写入新里程碑文档的 `## Bugs` 表）
- **范围外（用户 m11494 裁定）**：插件扩展点不在本里程碑，保留在 `docs/PRODUCT.md`「阶段 0 待规划 TODO」。

### v0.7.0 会话与对话 ✅ 已完成
- **核心功能**：把 v0.6.0 的只读对话壳接通真实 ACP 会话——新建会话、发 prompt、事件流落库与增量拉取、工具调用卡片吃真实数据；权限请求坚持本机应答（不经 Hub）。
- **子任务预估**：6 个（ACP 会话类型投影与 JSON-RPC 客户端、node 侧 agent 子进程会话管理、protocol 会话命令帧、Hub 会话 API 与事件落库、对话页接线、缺陷池修复）
- **依赖**：v0.6.0 前端设计（对话工作区 / 三主题页面已就位）
- **版本类型**：minor
- **版本号**：v0.7.0
- **缺陷池 bug**：1 个（`mise run cli` 不支持透传 fdnode 参数，无法用它执行 join 接入（🟡）——已由本步骤逐条写入新里程碑文档的 `## Bugs` 表）
- **范围外**：会话导入（`session/list` + `session/resume`）、轨迹查看、插件扩展点——留后续里程碑
- **前置风险**：ACP 真实会话需在配 `DEEPSEEK_API_KEY` 的环境实机补验；无 key 时只能到协议/落库层闭环，实机对话列为验收条件待补

### v0.8.0 阶段 0 收尾：会话导入与轨迹 ✅ 已完成
- **核心功能**：闭合阶段 0 剩余能力——会话导入（`session/list` 列出 id+cwd、`session/resume` 接上继续，不回放历史消息，agent 未上报能力则隐藏入口）、轨迹查看页（会话事件流只读：类型 / 输入 / 输出 / 耗时 / 归属节点）、对话侧栏权限请求（展示当前挂起请求、本机应答、不经 Hub 中转）、node 一键安装脚本（探测平台 → 从 Hub 下载二进制 → SHA256 校验 → join → 注册 user 级服务，接入设备页显示可复制命令）、Hub 托管 node 二进制（Docker 镜像内置全平台二进制 + 二进制部署时下载到本地目录再提供；设备只从 Hub 拉，不直连 GitHub）。完成后阶段 0 完整闭合，下一里程碑进入阶段 1「项目与任务」。
- **子任务预估**：8 个（ACP 投影、protocol 帧、node 导入管理、Hub 导入 API + 轨迹、Web 导入/轨迹/权限 UI、Hub 托管 node 二进制、一键安装脚本、端到端联调与 100% 覆盖）
- **依赖**：v0.7.0 会话与对话（会话底座 / 事件流 / 工具卡片已就位）
- **版本类型**：minor
- **版本号**：v0.8.0
- **缺陷池 bug**：0 个（缺陷池为空）
- **范围外**：插件扩展点（用户 m11494 裁定暂不做，保留在 `docs/PRODUCT.md`「阶段 0 待规划 TODO」）；阶段 1 项目与任务；**node 自动从 Hub 获取更新**（用户裁定拆到 v0.9.0 独立里程碑——需进程模型重构 supervisor/worker 或 Windows 自替换 + UpdatePhase 状态机，REX 源码实测 12 变体、文档误述 13 阶段，规划时以源码为准）
- **前置风险**：会话导入的 `session/list`/`session/resume` 能力需在配 `DEEPSEEK_API_KEY` 的环境实机补验（DSH 已实测支持 `session/list|resume|close`，不支持 `session/load`）；无 key 时只能到协议 / 落库 / UI 层闭环，实机导入列为验收条件待补

### v0.9.0 node 自动更新 ✅ 已完成
- **核心功能**：node 自动从 Hub 获取更新——心跳上报 `node_version`（`protocol::Heartbeat.node_version` 已存在，`crates/protocol/src/lib.rs:215`）→ Hub 比对 → 经 WS 推送更新指令（version / download_url / sha256）→ worker 从 Hub `/api/node-binary`（`crates/hub/src/http.rs:615`）下载到 `.tmp` + SHA256 校验 → 写 `update-state.json` → 以 `protocol::NODE_UPDATE_EXIT_CODE`（v0.9.0 钉死的唯一值，worker/supervisor 共享同一常量）退出 → supervisor 原子替换（Windows 处理文件锁）+ 健康检查 + 失败回滚。参考 REX 真实代码（`UpdatePhase` 枚举 `/root/workspace/REX/crates/rex-common/src/update.rs:56`、worker `crates/rex-agent/src/updater.rs`）：实测 **12 个变体**——`Idle / Downloading / Verifying / Replacing / Restarting / Error / Requested / StartingNew / Committed / RollingBack / RolledBack / Failed`；REX 自身文档矛盾：`update.rs:88` 注释写 exit(10)、`updater.rs:3,21` 写 exit(42)，main 分支文档又误述 13 阶段——**三处均不照抄**，v0.9.0 落地时逐个实测确定。
- **子任务预估**：7 个（protocol 更新命令帧、更新状态类型投影、Hub 版本比对与 WS 下发、node worker 下载/校验/状态落盘、supervisor/worker 进程模型重构与原子替换回滚、Web 设备页更新状态展示、端到端联调与 Rust/前端 100% 覆盖）
- **依赖**：v0.8.0 Hub 托管 node 二进制（`/api/node-binary` 下载源）；当前 fdnode 单进程（`crates/node/src/main.rs:107 run_default_session_with`）需重构为 supervisor/worker 双层，服务定义（systemd/launchd/schtasks）由拉 worker 改为拉 supervisor。
- **版本类型**：minor
- **版本号**：v0.9.0
- **缺陷池 bug**：0 个（缺陷池为空）
- **范围外**：**agent 自动升级 / 代装 agent / 安装环境检查**——阶段 0 硬约束，agent ≠ node；本里程碑只做 node（fdnode 设备进程）更新，不碰 agent；不照抄 REX 的 exit code（10 vs 42 矛盾，实测确定）；不做设备级多资源管理台、不做进度百分比；阶段 1 项目与任务（本里程碑完成后再做）；插件扩展点（用户 m11494 裁定保留不做）。
- **前置风险**：① supervisor/worker 是重大进程模型变更，Windows 自替换受文件锁限制，需实机验证（Windows CI 已有，但跨版本自替换需额外 e2e）；② exit code 语义 REX 自身矛盾，须在 worker/supervisor 两端实测钉死；③ 跨版本升级需构造两个版本二进制，覆盖率 100% 门禁下每个新分支必须有可证伪用例，不可达分支不得用 fallback 硬凑。

### v0.10.0 项目与任务底座 ✅ 已完成
- **核心功能**：进入阶段 1，建立项目 → 任务 → 执行的最小闭环——项目布尔 `has_code` 代码开关与归档（旧三形态 center/mirror/isolated 已废弃，老库仅在一次性迁移时映射为 `has_code`：`center→1`、`mirror`/`isolated→0`）、固定目录绑定、任务 `1:N` 执行与六态、失败原因/不自动回退/换条件重试、能力硬过滤 + 负载排序调度、任务级设备/agent 约束与 `done_when` 判据。完成后在一个项目里创建两个任务并派到两台设备上跑，互不干扰，各自产出回到项目。
- **子任务预估**：8 个（项目/任务/执行数据模型与归档、协议帧与状态投影、Hub 项目与任务 API、设备绑定与固定目录、任务调度与重试约束、node 侧执行与 worktree 隔离、Web 项目页/任务看板最小闭环、端到端联调与 Rust/前端 100% 覆盖）
- **依赖**：v0.9.0 node 自动更新；阶段 0 设备 / agent / 会话 / ACP 轨迹底座
- **版本类型**：minor
- **版本号**：v0.10.0
- **缺陷池 bug**：0 个（缺陷池为空）
- **范围外**：阶段 2 进度摘要 / 时间线 / 收件箱 / 失败面板 / 执行复盘；阶段 3 issue / PR / CI / 管家 / 飞书；阶段 4 REX 资源访问；任务模板（项目内复用快照，留后续里程碑）；看板过滤 / 搜索 / 批量、项目主题色、金额折算、跨执行对比、全局任务流、定时任务、DAG、通用文件同步、多用户 / RBAC / SaaS。
- **前置风险**：① 固定目录与 worktree 需要设备侧文件系统操作，不能把 fs/terminal host capability 暴露给 agent；② `done_when` 是机器判据 + 人话双轨，只有描述 must 标「需人工验收」，验收是这个产品唯一价值锚点；③ 调度过滤为空必须停下说明，不降级凑数；④ 两个设备并行执行需要真 e2e 或诚实标注覆盖边界，100% 行覆盖率不能用假测试凑。

### v0.11.0 代码区最小闭环 ✅ 已完成
- **核心功能**：`has_code=1` 项目建 Hub 裸仓库 + 绑远端（名称/url/策略/凭证指纹）+ 先推 Hub 再同步远端（push/pull/push_pull 完整策略）+ 任务分支推到 Hub 仓库 + 人工合入。验收：任务分支推到 Hub 仓库，页面出 diff。
- **子任务预估**：6 个（数据模型与迁移、Hub 裸仓库与任务分支、远端绑定与凭证、推送同步与分叉报错、Web 代码区与 diff、端到端联调与 100% 覆盖）
- **依赖**：v0.10.0 项目与任务底座；`docs/DESIGN-v0.11.md` §4、§12 D3、§12.1；`docs/architecture/stage3-git.md`
- **版本类型**：minor
- **版本号**：v0.11.0
- **缺陷池 bug**：0 个（缺陷池为空）
- **范围外**：平台融合（issue/PR/checks 轮询）、内容区、能力授予框架、子任务 DAG、阶段2 进度页、REX、AI Gateway，全部留后续里程碑。
- **前置风险**：① `git` 子进程必须清父进程 `GIT_*`/`SSH_*` 环境；② 凭证 secref 只存文件名、响应只回指纹、永不进日志/轨迹；③ 无远端是正常态，不做隐式 fetch 兜底。

### v0.11.1 内部解耦 ✅ 已完成
- **核心功能**：不改协议、不改裁定，只拆文件边界——`crates/hub/src/git.rs`（2653 行）拆为 `engine`（执行器与裸仓操作）、`outbox`（同步队列与处理）、`http`（路由与载荷）三模块；`crates/node/src/lib.rs`（3623 行）拆为 `probe`（扫描探针）与 `wire`（WS 会话与心跳）两模块（既有 `session.rs` 不动）；`crates/hub/src/http.rs`（10324 行）业务逻辑不动，仅把 6697 行 `#[cfg(test)] mod tests` 外移为 `http/tests.rs` 子模块。拆分后行为逐字节不变，100% 行覆盖率门禁兜底每条分支。
- **子任务预估**：3 个（git.rs 按职责拆模块、node lib.rs 按探针/会话拆模块、http.rs 测试外移与路由收敛）
- **依赖**：v0.11.0 代码区最小闭环
- **版本类型**：patch
- **版本号**：v0.11.1
- **缺陷池 bug**：0 个（缺陷池为空）
- **范围外**：任何协议帧、wire 形状、阶段 0 裁定（节点外联/Hub 不 spawn/权限本机/两套身份）的变更；新功能一概不进本里程碑。
- **前置风险**：① 纯文件移动会带出大批无意义 diff，提交按拆出文件分组、逐组验门禁；② 100% 覆盖率下搬运不能丢测试，拆完先跑 cov-gate 再谈收尾。

### v0.11.2 前端原型对齐与 E2E 流程测试 ✅ 已完成
- **核心功能**：把原型2（新信息架构，已落码后删除）落到 Vue——左栏「对话（默认）/ 设备 / 项目」+ 底部「更多」（主题/改密/资源库折叠/退出），删首页假派活框；对话页三列（会话列表/事件流/右常驻信息栏含 diff）、会话头补全（状态·agent@device·cwd·时长·模型只读·停止/释放，`#/chat/<sessionId>` 定位）；设备页合并双列表为行内展开；项目列表常驻左栏、点选直达看板全幅、未归入项目显待归档对话；并用 `browse`（`@opencode/browser`）真实浏览器跑六条 E2E 流程（登录落对话、项目直选、设备展开、新建会话+停止/释放、hash 直达、空状态接入）；对齐验收后删除两版原型并停 8004 静态服务。
- **子任务预估**：8 个（壳与导航重构、对话页对齐、设备页合并、项目左栏直选+看板全幅、设置降级、browse E2E、缺陷池 P3 卸载路径、删原型收尾）
- **依赖**：v0.11.1 内部解耦；原型单文件（落码后删除）
- **版本类型**：patch
- **版本号**：v0.11.2
- **缺陷池 bug**：1 个（node 缺卸载路径：无 uninstall.sh/ps1、页面无卸载入口、Hub 无删除设备接口（P3）——已由 planner 逐条写入 `.mdflow/milestones/v0.11.2-前端原型对齐与E2E.md` 的 `## Bugs` 表，并在规划时从缺陷池删行）
- **范围外**：后端接口/协议、阶段 0 裁定变更；任务模板、插件扩展点、阶段 2/3/4 能力，全部留后续里程碑。
- **前置风险**：① `App.vue` 被多子任务认领，依赖顺序见里程碑文档「设计核对点」文件认领自查；② `browse status` 当前 `not installed`，E2E 子任务须先 `browse install` 并冒烟本地页；③ 流④（新建会话真对话）需真 ACP agent 在线，无环境时诚实 SKIP，不编造 PASS。

### v0.11.3 前端接口闭环与全流程验收补强 ✅ 已完成
- **核心功能**：以 v0.11.2 已交付页面、里程碑设计边界与 `step4d` 验收报告为对齐基线（两版原型文件已删除，不再以文件为像素级真值），逐页核对前端调用与 Hub 现有真实接口，修复页面到接口的事实漂移；扩展 `browse` 端到端脚本覆盖登录/设备接入入口/项目直选/任务看板/会话新建与控制/hash 直达等页面全流程，并在有真 `fdnode` 与可用 agent 时联调到在线设备、agent 扫描与事件流，无环境时诚实 SKIP。
- **子任务预估**：6 个（对齐基线与缺口冻结、前端接口逐页审计与接线、browse 全流程脚本扩展、真 fdnode/agent 联调或诚实 SKIP、Rust/前端 100% 门禁与构建、版本与文档收尾）
- **依赖**：v0.11.2 前端原型对齐与 E2E；`scripts/e2e-browse/run.mjs` 既有六流；当前 Hub 已实现的 `/api/*` 接口
- **版本类型**：patch
- **版本号**：v0.11.3
- **缺陷池 bug**：0 个（缺陷池为空）
- **范围外**：ACP registry、任务模板、任务进度图 / 甘特图、语音输入 / 实时语音、插件扩展点；不恢复原型文件、不改 Hub↔node 协议 / SQLite / 阶段 0 裁定；不跑 `mise run ci`。
- **前置风险**：① 原型文件已删除，若用户要求像素级视觉重对齐，必须先恢复原型或提供截图，否则以 v0.11.2 已验收页面为唯一基线；② 当前无 `fdnode` 运行，真 join → 在线 → agent 扫描 → 会话发送链路只能按环境缺口 SKIP，不假 PASS；③ E2E 必须 `--base <PAGE_URL>` 传入地址，脚本不内置 IP/端口。

## 发布流程

- **唯一 workflow**：`.github/workflows/release.yml` 从 `origin/main` 复制后按当前
  develop 适配；仓库没有第二个 workflow，普通 push 与 PR 不触发远端流水线。
- **触发规则**：推送 `v*` tag（如 `v0.5.0`）触发唯一的远端 workflow；也支持
  `workflow_dispatch` 手动补发已存在的 tag。本地打 tag 并推送：
  `git tag v0.5.0 && git push origin v0.5.0`。
- **远端门禁**：同一个 workflow 中的 `gate-static` / `gate-coverage` / `gate-web`
三个 job 的步骤名逐项映射本地 `mise run ci` 的门禁项；CI 直接调用 cargo / bun / 脚本，
不安装也不调用 mise。任一项失败，所有构建与
  Release 跳过。
- **覆盖率与前端门禁**：`gate-coverage` 运行 `bash scripts/cov-gate.sh`，行覆盖率
  硬门槛为 **100%**（Rust 与前端一致）；`gate-web` 依次运行 `web-check`、
  `web-test`、`web-cov`、`web-build`。
- **构建产物**：Linux 二进制为 musl 静态链接的 `fdhub` / `fdnode`（amd64 与 arm64）；
  桌面二进制为 `fdnode`（Windows amd64、macOS arm64）。前端 dist 只在编译期嵌入，
  不单独作为附件上传。
- **Release 附件**：上述 6 个二进制加 `SHA256SUMS`，共 7 个文件；发布说明从
  `CHANGELOG.md` 的当前版本段生成。
- **Hub 托管 node 二进制**：发布 workflow 把 6 个构建产物归拢到
  `dist/node-binaries/{os}/{arch}/fdnode[.exe]`，根 `Dockerfile` 将该目录内置到
  `/app/node-binaries` 并设置 `FD_NODE_BINARIES_DIR=/app/node-binaries`。
  二进制部署时，把同一目录放在本地并由环境变量指向即可；Hub 对设备提供
  `GET /api/node-binary?os=&arch=`，os 仅接受 `linux|windows|darwin`、arch 仅
  接受 `amd64|arm64|armv7`，拒绝 `..`、绝对路径与大小写变体（400 带错误码）；
  文件缺失返回 404 `arch_not_supported`；成功响应带 `X-SHA256`。设备只从 Hub
- **一键安装脚本**：接入页按平台显示可复制的一键命令；脚本由 Hub 自身以
   `GET /install.sh` / `GET /install.ps1` 提供（编译期嵌入 `scripts/install.*`）。
   Unix 用 `bash -s -- --hub "$HUB" --token "$T"`，Windows PowerShell 用
   `irm "$HUB/install.ps1" | iex; Install-Fdnode -Hub "$HUB" -Token "$T"`；
   脚本探测平台、从 Hub 下载二进制并校验 `X-SHA256`，再执行 `fdnode join`
   与 user 级服务注册（Linux systemd user / macOS LaunchAgent / Windows
   `schtasks /sc onlogon`）。`FDNODE_HOME` 可覆盖安装目录。Hub 不提供任何
   入站端口，设备全程主动外联；脚本不直连 GitHub。
- **一键卸载脚本**：与安装镜像，Hub 以 `GET /uninstall.sh` / `GET /uninstall.ps1`
   提供（编译期嵌入 `scripts/uninstall.*`），接入页按平台显示可复制命令。
   先停服务（Linux systemd user / macOS LaunchAgent / Windows 登录任务）再删
   `~/.fdnode`（或 `FDNODE_HOME` 的父目录）；只清本机文件，不删 Hub 设备记录。
   根目录守卫拒绝 `/`、盘符根、用户主目录本身与相对路径。
- **范围裁剪**：安装脚本是 Hub 提供的小段文本，不作为 Release 附件单独上传，
   不从 `origin/main` 继承对应附件。容器镜像由唯一 workflow 构建并推送到 GHCR，
  供自托管部署直接拉取。
- **本地日常守卫**：`mise run -j 1 ci` 仍是本地日常唯一守卫；tag 推送后才触发
  远端唯一 workflow。
