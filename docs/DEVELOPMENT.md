# Foundry 开发文档

本文件记录开发约定与里程碑划分。产品边界见 `docs/PRODUCT.md`；设计确认状态见 `docs/CONFIRMATIONS.md`；原型与 E2E 见 `docs/design-prototype-v2/`。

## 开发基线

- 当前 `main` 已实现对话优先的 Rust workspace（`apps/hub`、`apps/node`、`crates/*`）与前端（`packages/web`）：新对话、会话事件流、权限经 Hub 应答与 bypass、模型提供商 / 技能 / 偏好、环境作用域与资源工作台、Registry 在线缓存均已落地。
- `.mdflow/milestones/` 记录本地里程碑状态（gitignored）；当前进行中里程碑：`v0.1.15` 缺陷池收口与会话附件上传。
- 前端 UI 的像素 / 布局真相源是 `docs/design-prototype-v2/index.html`，操作路径真相源是 `docs/design-prototype-v2/README.md`；旧原型 `docs/design-prototype-final/` 已删除。v2 原型已按 `docs/CONFIRMATIONS.md` §32 更新，UI 子任务以更新后的 `index.html` 与 `README.md` 为比对基准。
- 2026-12-24 §31 确认对话优先入口与环境 / 节点作用域；**2026-12-25 §32 重新拍板「项目回归、标签退役」**：项目按 `project_id` 归属会话（0 或 1 个），绑定多环境候选（至少 1 个）、可选 Git 平台仓库与合入方式、默认做法；只归档 / 恢复不删除；「任务」即项目会话，不恢复 `project_tasks` 表与静态任务抽屉；新增全局「Git 平台」对象；工作目录固定于 node `${FDNODE_WORK_DIR}` 并按需使用 `git worktree`；Foundry 托管会话的步骤状态以 Hub DB（ACP `plan` 上报）为唯一真相源，不读不写仓库 `.mdflow/` 文件。
- **代码与 SQL 均不兼容旧版（未发布阶段，用户 2026-12-24 与 2026-12-25 两次裁定）**：schema 直接重写初始建表脚本，不保留迁移链 / `ALTER` 回填 / 兼容视图 / 双写；旧 `tags` 表、标签 API、标签前端视图与测试直接删除，不留弃用层或兼容开关。
- 旧 `develop` / `agent/*` 仅作参考，不继承旧实现、旧文档和旧目录结构。
- 一次只规划一个里程碑；方案审核需要用户确认。
- Rust 与前端行覆盖率门槛均为 100%。
- Rust 门禁必须走 `mise exec -- <command>` 或 `mise run <task>`。




## 里程碑划分

### v0.1.0 可登录的产品外壳与页面骨架 ✅ 已完成
- **核心功能**：把已定稿原型落成可登录、可浏览、可续期、可退出的 Web 产品外壳；先交付用户能看见的设计骨架，工程底座作为实现依赖并入，不单独形成里程碑。
- **承接阶段**：`docs/PRODUCT.md` 阶段 1「单用户入口与页面骨架」；阶段 0 工程约束并入本里程碑作为底座。
- **子任务预估**：8 个
  1. 工程底座：根 `Cargo.toml` / Rust workspace / hub 最小服务、SQLite WAL + busy_timeout、Vue 3 + Bun、前端仅本地调试 `0.0.0.0:3002` / Hub `0.0.0.0:8080` 默认端口、`FD_WEB_DIST` 编译期嵌入（`embed-web` feature）。
  2. 质量门禁：Rust / 前端 100% 行覆盖率、`mise exec --` 门禁、`mise run ci` 逐项记录命令 / 阈值 / 实际值。
  3. 单用户身份：未设置密码进入引导页，已设置密码进入登录页；密码 + cookie；首次设置密码与确认密码；无自助找回。
  4. 首次启动引导：创建环境 → 创建项目 → 接入节点 → 进入工作区；页面可展示步骤与跳转，不要求真实接入节点。
  5. token 与退出：token 过期原地弹窗续期，不跳登录页；主动退出走二次确认，退出无快捷键。
  6. 全局布局：左侧栏顺序环境 → 项目 → 最近会话；命令搜索；底部通知常驻 + 更多上弹菜单；快捷键列表；手机端按钮点击抽屉，不做左拉手势。
  7. 页面骨架：工作区、项目、环境、会话列表、通知、审计、设置、Agent 注册表入口；按原型路由 / `show()` 场景逐项对齐，页面可浏览但不接真实 node / agent / 任务数据。
  8. 品牌与响应式：Logo 方案 C、favicon、桌面高信息密度布局、手机端基础响应式规则。
- **依赖**：无；这是后续节点接入、ACP 会话、环境资源和项目任务的前置外壳。
- **版本类型**：minor
- **版本号**：v0.1.0
- **不在范围**：真实 node 接入、真实 ACP 会话、资源 MCP、项目任务调度、mdflow 投影、桌面端操作电脑。
- **完成情况**：5 个子任务全部完成；唯一 `release.yml`、`fdhub` / `fdnode` `--version`、`install.sh`、多架构 `Dockerfile` 与 README / 文档同步落地；`mise run ci` 逐项通过（Rust 行覆盖率 18176/18176 = 100%，前端 Lines 100% 1502/1502），`scripts/check.sh` C7–C11 与 28 条负向自测全部 PASS；tag `v0.1.11` 发布流水线已触发。
- **完成判据**：
  - 未登录访问只到登录页或首次引导页。
  - 登录后能浏览所有主要页面骨架，左侧栏与原型一致。
  - token 过期不跳回登录页，原地续期后保留当前页面状态。
  - 手机端通过按钮打开抽屉，底部无导航。
  - 页面结构与 `docs/design-prototype-v2/index.html` 和 `docs/design-prototype-v2/README.md` 对齐（v0.1.0 当时对齐旧原型，旧原型已删除）。
- **覆盖的功能状态**：`docs/PRODUCT.md` 中「工程与质量基线」「身份与安全」「手机端与品牌」里已标为 `[x]` 的项，以及通知 / 审计 / 设置 / 快捷键页面骨架。

### v0.1.1 节点接入与 ACP 会话闭环 ✅ 已完成
- **核心功能**：让节点主动外联接入 Hub，页面可见节点与 Agent；用通用 ACP 客户端实现会话创建、恢复、分栏和事件流闭环。
- **承接阶段**：`docs/PRODUCT.md` 阶段 2「节点接入与 ACP 会话闭环」。
- **子任务预估**：7 个
  1. 节点身份与准入：fdnode 密钥对 / 指纹、一次性准入令牌、主动外联握手与心跳。
  2. Hub 节点状态投影：在线 / 离线节点、节点详情、Agent 列表与实测状态；Hub 不提供入站端口。
  3. ACP Registry 消费骨架：通用 ACP 客户端、registry 元数据模型、扫描 + 手填 bin + 页面重新扫描入口；不为具体 agent 写逻辑。
  4. ACP initialize 三态：2s 握手，输出没找到 / 起不来 / 能用；node 管理 agent 生命周期，Hub 不 spawn agent。
  5. 会话导入和恢复：只用 `session/list` + `session/resume`，不读 agent 私有数据库，不回放历史消息。
  6. 工作区会话交互：新 Agent 会话、自动选择、单 pane / 分栏 / 多开、会话列表继续与新分栏打开、单列事件流和扩展输入区。
  7. 通知 / 审计最小闭环：节点接入、Agent 握手失败、会话创建 / 恢复写入通知与审计。
- **依赖**：v0.1.0 可登录的产品外壳与页面骨架。
- **版本类型**：minor
- **版本号**：v0.1.1
- **缺陷池 bug**：0 个（docs/BUGS.md 不存在）
- **不在范围**：环境 CRUD、资源 MCP、项目任务、mdflow 投影、桌面端操作电脑、S2 能力边界；node / fdnode 自动升级、自动分发、自动安装与自动重启更新均不做，节点版本由使用者自行管理。
- **待确认项**：ACP Registry 首版消费形态、distribution 元数据是否参与启动发现、Registry 条目与手填 bin 优先级、authMethods 衔接；这些项在 CONFIRMATIONS.md 仍为待确认，规划不擅自定案。
- **完成判据**：
  - 一个远程节点可主动外联 Hub，并在页面可见节点 / Agent。
  - 至少一个 ACP agent 能被发现并完成 2s initialize 三态判定。
  - 工作区能创建、恢复、分栏打开 Agent 会话。
  - Hub 不 spawn agent，权限确认不经 Hub 中转。

### v0.1.2 环境与资源 MCP ✅ 已完成
- **核心功能**：让环境成为真正的执行上下文：环境 CRUD 与快照复制、资源嵌在环境下管理并控制 MCP 暴露、Agent 配置版本与同步、节点准入令牌接入。
- **承接阶段**：`docs/PRODUCT.md` 阶段 3「环境与资源 MCP」。
- **子任务预估**：5 个
  1. 环境模型与 CRUD：环境列表、详情、创建、编辑、一次性快照复制。
  2. 资源模型与 MCP 候选：资源嵌在环境下，支持新建 / 编辑，控制是否作为 MCP 与只读 / 可写模式。
  3. Agent 配置清单：模型提供商、Skills、Rules / Instructions、Context 四个清单，保存生成新版本并标记待同步。
  4. 节点与准入接出：环境页初始化 / 撤销一次性准入令牌，Agent 注册表入口与节点实测状态投影。
  5. 配置同步与可见性：同步结果可观察；敏感资源仍按任务授权，不提前实现任务系统。
- **依赖**：v0.1.1 节点接入与 ACP 会话闭环。
- **版本类型**：minor
- **版本号**：v0.1.2
- **缺陷池 bug**：1 个（生产页面与原型样式差距大（🟡）——已由本步骤写入新里程碑文档的 `## Bugs` 表，并在规划时从缺陷池删行）
- **不在范围**：项目任务执行、mdflow 投影、桌面端操作电脑、S2 能力边界；不重新讨论已确认产品边界。
- **完成判据**：
  - 环境能绑定节点、agent 与资源 MCP 候选；资源编辑与复制按快照语义，不复制秘密明文、节点身份或准入令牌。
  - Agent 配置四清单保存生成新版本并标记待同步；同步结果可观察，且不清空权限边界。
  - 敏感资源不能被绕过任务授权；不实现任务系统。
  - 全部质量门禁通过，前端覆盖率保持 100%，按原型场景对照无空白截图。

### v0.1.3 项目主轴与任务看板 ✅ 已完成
- **核心功能**：让项目成为主轴：项目 CRUD、统计、环境绑定规则与静态任务看板。
- **子任务预估**：5 个
  1. 项目模型与 CRUD：创建 / 重命名 / 归档 / 详情投影。
  2. 项目统计与环境绑定：统计在跑 / 待决定 / 待验收 / 最近失败，项目页不设置「进入环境」按钮。
  3. 项目页任务看板：按状态分列，展示项目卡片与操作入口。
  4. 任务抽屉与时间线骨架：任务详情、时间线、唯一操作面入口。
  5. 前端联动与原型对齐：项目页、任务抽屉、左侧栏项目与通知入口按原型场景核对。
- **依赖**：v0.1.2 环境与资源 MCP；项目任务继承所选环境配置与资源 MCP 的边界。
- **版本类型**：minor
- **版本号**：v0.1.3
- **缺陷池 bug**：0 个（docs/BUGS.md 不存在）
- **不在范围**：真实任务执行 / mdflow 反向写入 / 审批通知闭环 / 桌面端操作页面。
- **完成判据**：
  - 项目页统计与看板可浏览，任务抽屉可从看板与通知入口打开，项目页不设置「进入环境」按钮。
  - 项目统计与任务看板可浏览，任务抽屉可从看板与通知入口打开。
  - 全部质量门禁通过，前端覆盖率保持 100%。

### v0.1.4 工作区交互收口 ✅ 已完成
- **核心功能**：补齐工作区 pane tab / 最近会话右键菜单与手机端面板 Tab 栈，桌面端布局保持 split / grid 语义。
- **子任务预估**：3 个
  1. pane tab 上下文菜单：关闭当前 / 关闭右侧 / 关闭其他 / 新建连接 / 复制标题。
  2. 最近会话上下文菜单：桌面右键与手机端长按 / `⋯` 打开，继续 / 新分栏打开。
  3. 手机端面板 Tab 栈与原型对齐：390x844 截图核对菜单与面板切换，保持生产抽屉规则。
- **依赖**：v0.1.3 项目主轴与任务看板。
- **版本类型**：minor
- **版本号**：v0.1.4
- **缺陷池 bug**：0 个（docs/BUGS.md 不存在）
- **不在范围**：真实任务执行、桌面端操作电脑、S2 能力边界、mdflow 反向写入。
- **完成判据**：
  - 桌面 pane tab 与最近会话右键菜单可用，手机端长按 / `⋯` 可达同类动作。
  - 手机端面板 Tab 栈不产生横向溢出，390x844 截图复核通过。
  - 全部质量门禁通过，前端覆盖率保持 100%。

### v0.1.5 工作区资源面板 ✅ 已完成
- **核心功能**：补齐 SQL 已保存查询 / 只读保护提示与手机 SSH 快捷键条，让资源 pane 按原型展示真实工作区内容。
- **子任务预估**：3 个
  1. SQL 资源面板：已保存查询列表、SQL 编辑器、只读运行与保存反馈。
  2. 只读 SQL 保护：执行层拒绝写 SQL 与多语句，不只依赖工具名。
  3. 手机端 SSH 快捷键条：↑ ↓ ← → Tab Esc 在 390x844 可见并可点击。
- **依赖**：v0.1.4 工作区交互收口；沿用现有 pane / tab 和节点侧 ACP 边界。
- **版本类型**：minor
- **版本号**：v0.1.5
- **缺陷池 bug**：0 个（docs/BUGS.md 不存在）
- **不在范围**：真实 MCP 执行后端、权限确认中转、S2 能力边界、桌面端操作页面。
- **完成判据**：
  - SQL 资源 pane 展示已保存查询 / 编辑器 / 结果骨架，写 SQL 与多语句被拒绝且有可见提示。
  - 手机 SSH pane 快捷键条可见，点击给出已发送按键反馈。
  - 全部质量门禁通过，前端覆盖率保持 100%，390x844 截图复核无横向溢出。

### v0.1.6 通知与审计上下文增强 ✅ 已完成
- **核心功能**：补齐通知 mdflow 上下文与任务关联搜索，让通知与审计可追溯到当前步骤、审查轮、Bugs、报告与 git 基准。
- **子任务预估**：3 个
  1. 通知上下文：审批 / 拒绝 / 完成 / 失败通知带 mdflow 上下文，并可从通知直接打开任务。
  2. 左侧栏搜索：按项目内自建任务标题 / id 搜索并打开任务抽屉。
  3. 原型对齐与门禁：390x844 截图复核通知与任务抽屉，完成审查轮与全量门禁。
- **依赖**：v0.1.5 工作区资源面板；沿用项目任务看板与通知页现有边界。
- **版本类型**：minor
- **版本号**：v0.1.6
- **缺陷池 bug**：0 个（docs/BUGS.md 为空）
- **不在范围**：mdflow 反向写入、真实任务执行、真实后端调度与 mdflow 投影、桌面端操作电脑、S2 能力边界。
- **完成判据**：
  - 通知项展示 mdflow 上下文并可打开对应任务。
  - 左侧栏搜索能定位项目内自建任务并打开任务抽屉。
  - 全部质量门禁通过，前端覆盖率保持 100%，390x844 截图复核无横向溢出。

### v0.1.7 后端能力补齐 ✅ 已完成
- **核心功能**：按用户裁定，把此前仅在前端呈现的能力在后端补齐：真实任务执行 / 调度、mdflow 只读投影与调度事件、敏感资源按任务授权、通知与审计的真实闭环，以及环境 / 资源右键动作。
- **承接阶段**：`docs/PRODUCT.md` 阶段 3 与阶段 4 中尚未后端落地的能力；本版本只做后端与必要联动，不改手机端已有交互规则。
- **子任务预估**：待规划
  1. mdflow 只读投影与调度事件：不反向改 mdflow 状态，不把 Bugs 表逐条拆成 Foundry 子任务，不用平台任务状态驱动 mdflow GUARD。
  2. 真实任务执行与审批 / 拒绝 / 完成 / 失败事件闭环：审批动作转成调度事件，通知与审计持久化。
  3. 敏感资源按任务授权：作为资源 MCP 暴露之后的第二层开关，不能绕过任务授权。
  4. 环境 / 资源右键动作与 `docs/TASK-SPEC.md`：只写 Foundry 对 mdflow 的适配规则，不复制 mdflow 全文。
- **依赖**：v0.1.6 通知与审计上下文增强。
- **版本类型**：minor
- **版本号**：v0.1.7
- **缺陷池 bug**：1 个（手机端顶部快捷导航按钮（🟢）——已由规划步骤逐条写入新里程碑文档的 `## Bugs` 表，并在规划时从缺陷池删行）
- **不在范围**：手机端 E2E 流程、桌面端操作电脑、S2 能力边界、mdflow 反向写入。
- **完成判据**：
  - 后端具备真实任务执行 / 调度与持久化的通知审计闭环，前端只读投影与后端一致。
  - mdflow 只读投影与调度事件可用，且实测不反向修改 mdflow 状态。
  - 敏感资源按任务授权可用，无法绕过。
  - 全部质量门禁通过，Rust 与前端行覆盖率保持 100%。

### v0.1.8 前端与原型对齐 ✅ 已完成
- **核心功能**：以最终原型为视觉与交互真相源，逐场景收口生产前端的 PC / 手机端布局、样式与关键交互，并把 v0.1.7 已有后端能力接到前端可见流程。
- **承接阶段**：`docs/PRODUCT.md` 阶段 1-4 已实现页面的视觉收口，以及阶段 5 手机端、品牌与体验收口；本版本做前端对齐、后端能力的前端对接与必要测试。对接中补齐了缺失的后端接口（项目 / 任务写操作、节点注册表读取等）与相应迁移，但不扩展产品边界。
- **子任务预估**：8 个
  1. 共享设计基线与基础组件：字体、颜色、间距、圆角、边框、按钮、焦点、表格、弹窗、Toast 等按原型统一。
  2. 全局外壳与左侧栏对齐：品牌位、搜索、环境 / 项目 / 最近会话顺序、通知 / 更多菜单、桌面与手机端行为。
  3. 工作区与会话页对齐：默认单 pane、上下文展开收起、单列事件流、输入区、面板 Tab 栈 / 多 pane 规则。
  4. 环境页与 Agent 注册表对齐：从这里开始、编号分区、环境卡片、资源 / MCP 列表、Agent 状态与注册表入口。
  5. 项目 / 任务抽屉与通知审计设置对齐：统计、环境绑定、看板、任务时间线、通知页、审计页、设置页、登录 / 引导页。
  6. PC / 手机端浏览器核对：用 browser CLI 在 1440×900 与 390×844 逐场景截图比较，按 `show()` 切换确认目标元素真实可见，修复差异并复验无横向溢出。
  7. 后端能力前端对接：把 registry 扫描 / 手填 bin、sessions 创建 / 恢复、任务决策、资源授权 / 访问、项目与环境写操作接到前端可见流程，替换静态展示与演示数据。
  8. 全量门禁与版本收尾：补前端用户可见行为测试、保持 100% 行覆盖率，逐项记录 `mise run ci`，完成版本元数据与发布文档。
- **依赖**：v0.1.7 后端能力补齐与手机端快捷导航。
- **版本类型**：minor
- **版本号**：v0.1.8
- **缺陷池 bug**：1 个（`docs/BUGS.md`：新建 Agent 会话只收名称而不是用户要对 Agent 说的话（🟡）——用户裁定本版本只记录，下个里程碑单独做对话通道）
- **不在范围**：扩展产品边界的后端能力（真实任务执行范围、mdflow 反向写入、S2 能力边界、桌面端操作电脑、node / fdnode 自动升级）；不复制原型专属顶部 `proto-bar`，不把原型硬编码演示数据搬到生产。
- **完成判据**：
  - PC 与手机端关键场景按最终原型逐项核对，差异清单与修复证据写入里程碑报告；截图只作为证据，不把大量图片塞进上下文。
  - 工作区、会话列表、项目 / 任务抽屉、环境 / 资源 / MCP、通知、审计、设置、登录 / 引导页在 1440×900 与 390×844 下结构与样式接近原型。
  - 手机端保持无底部导航、抽屉按钮点击打开，390×844 无横向溢出；原型 `show()` 场景切换对应的生产入口可达且目标元素可见。
  - v0.1.7 已有后端能力在前端有可见入口与反馈，真实 API 成功 / 失败路径可验证。
  - 全部质量门禁通过，Rust 与前端行覆盖率保持 100%。

### v0.1.9 对话入口、项目回归与 Git 工作区 ✅ 已完成
- **核心功能**：在已实现的对话优先底座上按 `docs/CONFIRMATIONS.md` §32 完成「项目回归、标签退役」：项目绑定会话（`project_id`）与多环境候选、Git 仓库与合入方式、默认做法；全局新增 Git 平台对象；会话统一 5 态并落进左栏、收件箱与项目看板；node 提供固定工作目录与独立 `git worktree`（锁定 `base_commit`、节点粘性、合入后干净自动清理）；步骤进度改为 ACP `plan` 通知上报并持久化到 Hub DB。代码与 SQL 不兼容旧版，直接重建 schema、彻底删除标签实现，不保留任何兼容层。
- **承接阶段**：`docs/CONFIRMATIONS.md` §32（全部 A–G 已确认项）；`docs/PRODUCT.md` §0–§12（v0.1.9 功能状态已标 `[已规划]`）。
- **子任务预估**：8 个
  1. Schema 与标签彻底下线（不兼容旧库）：重写 `apps/hub/migrations/` 为单一直接建库 schema（或清理后单一版本），删除 `tags` 表与 `chat_sessions.tag` 列；新建 `projects`（`id`、`name`、`environments` JSON 至少 1 个、`git_platform_id`、`git_repo`、`base_branch`、`defaults`、`merge_strategy`、`archived`）、`git_platforms`（`id`、`name`、`kind`、`base_url`、`credential_enc`、`credential_hint`、`clone_protocol`）、`session_steps`（`(session_id, seq)`、`title`、`status`、`started_at`、`finished_at`、`attempt`、`fd_detail`）；`chat_sessions` 增加 `project_id`、`fd_flow`、`fd_step_current`、`fd_step_done`、`fd_step_total`、`base_commit`、`fd_work_branch`、`fd_node_id` 并迁移旧 `tag` 字段相关全部代码；彻底删除标签 CRUD API、路由、`TagsView.vue` 与标签测试，会话绑定改用 `project_id`。
  2. 全局 Git 平台对象与加密凭据：新增 `git_platforms` 后端 store 与 CRUD API（`kind` 支持 `github` / `gitlab`、`base_url` 支持自建实例、`clone_protocol` 为 `https`/`ssh`），Token 用现有 `CredentialCipher` 加密入库、接口只回掩码 hint；实现 GitHub / GitLab REST 封装（创建 PR/MR、查询 PR/MR 合并状态、合并 PR/MR），错误可读且不泄漏 Token；补齐设置 / 对象作用域文档与测试（断言 Token 不出现在响应明文、日志、通知、审计）。
  3. 项目模型、CRUD、归档 / 恢复与 5 态会话状态机：实现 `projects` store 与 API（名称全局唯一、`environments` 非空校验、可选 Git 平台/仓库、`merge_strategy` 枚举 `pr_manual`/`pr_auto`/`local_merge`、只允许归档 / 恢复不提供 DELETE 物理删除接口）；会话改为通过 `project_id` 关联项目（创建后不变）；实现统一 5 态（`在跑` / `等你决定` / `待验收` / `已完成` / `失败`：turn 正常结束且无未答权限请求进入 `待验收`，合入成功或手动标记进入 `已完成`，继续 prompt 回到 `在跑`）与手动标记完成接口；归档项目（确认时返回在跑计数）在会话列表 / 收件箱查询中隐藏其名下会话但不中断执行，恢复归档一并恢复；环境 rename/delete 对 `projects.environments` 与 `project_id` 的引用处理同步更新。
  4. ACP `plan` 步骤上报与 Hub DB 投影：在 `crates/acp` 与 `crates/protocol` 照抄 ACP `plan` 条目字段与 `pending` / `in_progress` / `completed` 枚举投影（自加字段带 `fd_` 前缀），node 收到 `session/update` `plan` 时通过 node → Hub 签名接口上报；Hub 写入 `session_steps`（首次进入 `in_progress` 记 `started_at`，进入 `completed` 记 `finished_at`，重跑递增 `attempt` 并保留历史），更新会话 `fd_flow` / `fd_step_current` / `fd_step_done` / `fd_step_total`，并在事件流写一条 `tool_name = "fd.step"` 的 `tool` 事件；不支持 `plan` 的会话 `session_steps` 为空、不伪造步骤；Foundry 不读取也不写入仓库 `.mdflow/` 文件。
  5. node 固定工作目录、Git bare 缓存与 worktree 管理：node 在 `${FDNODE_WORK_DIR}` 下按会话固定分配目录——无项目 `default/<session_id>/`、绑仓库项目 `worktrees/<project_id>/<session_id>/`（分支 `fd/<project_slug>/<short_session_id>`）、纯目录项目 `projects/<project_id>/<session_id>/`；Git 项目在 `${FDNODE_WORK_DIR}/repos/<repo_key>.git` 维护 bare 缓存，首次创建前 `git fetch` 解析 `origin/<base_branch>` 的 commit 作为 `base_commit` 回传 Hub 落库，执行 `git worktree add -b` 创建目录；HTTPS Token 通过已加密 `SessionCommand` payload 下发，node 用 `git -c http.extraHeader=...` 临时传递（不写 `.git/config`、不改 remote URL、不进 agent 环境变量）；`ssh` 使用节点本机 SSH；追问与 resume 始终复用落库 `work_dir` 与 `fd_node_id`，绝不 reset 本地未提交改动。
  6. 节点粘性、换项目 / 换节点交接、Git 同步与三种合入及自动清理：resume / 追问固定路由到会话 `fd_node_id` 节点（不再按环境挑其他在线节点），节点离线时返回明确可读错误；实现「换项目 / 换节点新建会话」（新会话带 `project_id`、摘要 + 最近几轮上下文、标「续自 #N」，旧会话标「已转交」）；实现「同步主分支」（仅工作区干净且非运行态时 `fetch` + `rebase origin/<base_branch>`，冲突或脏目录明确报错并写事件流）；实现三种 `merge_strategy`（`pr_manual` push 分支 + Hub 建 PR/MR 并轮询确认合并、`pr_auto` 建后立即合并且失败置 `失败`、`local_merge` node 同步后本地 merge + push 且冲突/非快进拒绝报错绝不 `--force`）；合并确认后下发清理命令，仅当 worktree 干净且无未推送 commit 时 `git worktree remove` + 删临时分支并置 `已完成`，有残留改动则返回残留状态供二次确认清理。
  7. v2 原型更新与前端导航 / 页面改造（1440×900 与 390×844）：先更新 `docs/design-prototype-v2/`（`index.html`、`README.md`、截图）加入新左栏、顶栏 Git 平台、项目看板与 Git 平台页面、新对话项目选择器与移除标签页并核对 `show()` / hash 切换可见性；生产前端对齐：顶栏改为环境/节点/资源·MCP/模型提供商/技能/Git 平台 + 搜索/审计/设置，左栏改为顶部「新对话 / 收件箱（带角标）」+ 项目分组（进全部项目页、＋新建、未归档列表与 `⋯` 打开/编辑/归档）+ 会话分组（项目筛选下拉、项目名灰字标注）+ 默认收起的资源分组（窄屏为 `☰` 点击抽屉，无底部导航）；实现 `ProjectsView`（列表 + 归档显示/恢复 + 详情头部 + 5 态统计卡与 5 列看板，窄屏按状态单列）、项目编辑表单（多环境至少 1 个、Git 平台/仓库/分支、默认做法、合入方式）、`GitPlatformsView`（凭据只写掩码回显）、全部项目与收件箱按项目筛选（收件箱含 `等你决定` / `待验收` / `失败`）；`ChatView` 标签选择器改「项目」首项「无项目」并记住上次选择，多环境项目提供环境下拉，预览行含项目/仓库/分支；`ConversationView` 头部显示项目 chip（点击回项目看板）、分支 chip（悬停显示 `base_commit` 与工作目录）、合入方式选择与「合入」「同步主分支」「标记完成」按钮、节点离线提示条与「换节点 / 换项目新建会话」入口；⌘K 命令面板、快捷键与搜索文案去掉标签换成项目。
  8. 全量回归、文档同步与质量门禁：逐项对照 `docs/design-prototype-v2/index.html` / `README.md` 核对 1440×900 与 390×844（无横向溢出、抽屉点击开关、目标元素真实可见），保留少量截图证据；全仓 `grep` 确认无 `tags` 表 / 标签路由 / 标签视图残留，确认无 `project_tasks` 表与对项目仓库 `.mdflow/` 的读取代码；同步更新 `README.md`、`docs/PRODUCT.md`、`docs/DEVELOPMENT.md`、`AGENTS.md`（如有偏差）与 `docs/E2E.md`；测试只断言用户可见行为（无 `wrapper.vm` 白盒断言），Rust 与前端行覆盖率均 100%，逐项记录 `mise run lint` / `fmt` / `test-doc` / `cov-gate` / `check` / `cargo test` / `web-check` / `web-test` / `web-cov` / `web-build`。
- **依赖**：当前 `main` 上 v0.1.9 前序已完成的对话通道、权限经 Hub 应答与 bypass、模型提供商加密凭据下发、环境 / 资源作用域与 Registry 缓存；v0.1.8 的登录 / 身份 / 节点接入底座。开始步骤 1 前将旧里程碑文档改写为本条对应的里程碑文档并回到步骤 1（流程状态由重写的 `## Flow Status` 表达）。
- **版本类型**：minor
- **版本号**：v0.1.9
- **缺陷池 bug**：0 个（`docs/BUGS.md` 当前为空；此前 2 个缺陷池 bug「新建 Agent 会话只收名称」「Registry 元数据始终为空」已在 v0.1.9 前序开发中修复，里程碑 Bugs 表已标 `[x]` 并保留作历史证据）
- **不在范围**：会话中途更换模型与同节点中途更换 agent（2026-12-25 用户裁定留待后续里程碑，切换 agent 未来采用统一摘要续接；当前模型与提供商随会话通过 ACP `_meta` 下发并用 ACP 选择模型）、项目落点环境提交前硬约束（TODO）、Git 平台 issue 同步、computer use 节点能力模型与 S2 电脑能力边界、项目物理删除、`project_tasks` 独立任务表与静态任务抽屉、对项目仓库 `.mdflow/` 文件的读取或写入、跨环境选择资源、Hub 中转模型请求、Registry 自动安装 / 升级、node 自动升级、旧库 / 旧代码迁移兼容层。
- **待确认项**：无新增阻塞设计项（S2 与 ACP Registry 消费细节维持原状态，不在本里程碑强制定案）。
- **完成判据**：
  - 数据库全新初始化只建 §32 新 schema；全仓不存在 `tags` 表、标签 API / 视图，不存在 `project_tasks` 表；不存在读写项目仓库 `.mdflow/` 的代码路径。
  - 可在「Git 平台」页配置 GitHub / GitLab 凭据（页面只回显掩码），新建项目绑定多环境（至少 1 个）、可选仓库与合入方式；项目只支持归档（隐藏项目及名下会话且不杀在跑会话）与恢复。
  - 新对话可选「无项目」或某项目，记住上次选择，选项目自动预填默认 agent/模型并展示仓库/分支预览；会话归属按 `project_id`，改名不受影响。
  - 会话在 node 固定工作目录执行：无项目落 `${FDNODE_WORK_DIR}/default/<session_id>/`，Git 项目落独立 worktree 且并发会话基于各自锁定的 `base_commit` 互不干扰；追问与 resume 固定回同一节点与同一 cwd，节点离线给出明确提示且提供「换节点新建会话」。
  - 三种合入方式（`pr_manual` / `pr_auto` / `local_merge`）均可按项目默认或单次覆盖执行，遇冲突/保护分支拒绝报错可读且不 `--force`；确认合并且工作区干净、无未推送 commit 后自动清理 worktree，对话与 diff 摘要仍留在 Hub。
  - 支持 ACP `plan` 的 agent 上报步骤后在会话详情与看板卡片看到真实步骤状态、起止时间与 `3 / 6` 步数进度；统一 5 态状态流转正确，收件箱包含 `等你决定` / `待验收` / `失败` 且支持按项目筛选。
  - 1440×900 与 390×844 下顶栏 / 左栏 / 项目页 / Git 平台页 / 新对话 / 会话详情与更新后的 `docs/design-prototype-v2/` 一致，目标元素真实可见；全部质量门禁通过，Rust 与前端行覆盖率保持 100%，`mise run ci` 逐项记录。

### v0.1.10 会话中途换模型与同节点换 agent ✅ 已完成
- **核心功能**：在非 `在跑` 状态下允许会话中途切换模型（优先 ACP `session/set_model` / `session/set_config_option` 热切换并保留进程与上下文，不支持时以新模型 env 重启进程并 `session/resume` 原 `agent_session_id`）与同节点切换 agent（结束旧进程、在同一固定 `work_dir` 以新 agent `session/new`，统一摘要续接）；跨节点仍走「换节点新建会话」。
- **承接阶段**：`docs/CONFIRMATIONS.md` §31（2026-12-25 用户裁定会话中途换模型 / 同节点换 agent 列为后续 TODO 及实现方向）。
- **子任务预估**：8 个（ACP 模型能力读取与切换调用、Hub 模型切换 API 与状态校验、node 热切换与重启回退、同节点换 agent 与摘要续接、worktree 复用与步骤重置、前端模型选择器与换 agent 对话框、v2 原型与 README 更新、全量回归与文档同步）。
- **依赖**：v0.1.9 对话入口、项目回归与 Git 工作区（固定 `work_dir`、节点粘性、`fd_agent_session_id`、会话 5 态与 `session_steps` 投影）。
- **版本类型**：minor
- **版本号**：v0.1.10
- **缺陷池 bug**：0 个（`docs/BUGS.md` 当前为空）
- **不在范围**：跨节点换 agent（仍按「换节点新建会话」）、运行中自动排队 / 中断切换、agent 私有上下文导入、自动模型路由与成本估算、S2 电脑能力边界。
- **完成情况**：8 个子任务全部完成；协议 / node / Hub / 前端 / v2 原型 / 文档同步落地；`mise run fmt`、`lint`、`cargo test --workspace`、`test-doc`、`check`、`cov-gate`、`web-check`、`web-test`、`web-cov`、`web-build` 全部通过，Rust 与前端行覆盖率保持 100%。

### v0.1.11 CI 与发布流水线 ✅ 已完成
- **核心功能**：把现有 `ci.yml` 替换为唯一的 tag 触发发布流水线 `.github/workflows/release.yml`：门禁（`gate-static` / `gate-web` / `gate-coverage`）在产线内执行，全绿后构建 Linux musl 静态双架构 `fdhub` / `fdnode`、多架构 GHCR Hub 镜像，并发布带 `install.sh` 与 `SHA256SUMS` 的 GitHub Release；`fdhub` / `fdnode` 增加 `--version`，`scripts/check.sh` 增加 C7–C11 与负向自测。
- **承接阶段**：当前仓库已有的本地 `mise run ci` 门禁与 `.github/workflows/ci.yml`；参考旧仓库 `origin/main` 与 `v0.11.3` 的发布流水线结构（多架构 musl、GHCR、SHA256SUMS、install.sh、强门禁），按当前仓库裁剪（不引入桌面构建与 Hub 托管 node 二进制）。
- **子任务预估**：5 个（二进制名与 `--version` / 工具链锁文件、唯一 release workflow 与多架构 Dockerfile、`install.sh` 与 README、`scripts/check.sh` C7–C11 与负向自测、文档同步）。
- **依赖**：v0.1.10 完成态与当前 `mise.toml` / `scripts/cov-gate.sh` / `Dockerfile`。
- **版本类型**：minor
- **版本号**：v0.1.11
- **缺陷池 bug**：0 个（`docs/BUGS.md` 当前为空）
- **不在范围**：Windows / macOS 桌面构建与真机测试（`fdnode` 当前未跨平台编译）、Hub 托管 node 二进制下载端点（`GET /api/node-binary`）、一键 `fdnode join` 与系统服务注册、PR / main 推送远端触发（本地 `mise run ci` 仍是日常守卫）。
- **完成判据**：
  - 仓库只有一个 `.github/workflows/release.yml`，只在 `v*` tag 与 `workflow_dispatch` 触发；门禁步骤名与 `mise.toml [tasks.ci].depends` 双向一致，下游构建与 Release 全部 `needs` 门禁。
  - `fdhub` / `fdnode` 支持 `--version`；`packages/web/bun.lock` 入库，CI 用 `bun install --frozen-lockfile`。
  - `build-binaries` 在 `ubuntu-24.04` 与 `ubuntu-24.04-arm` 原生构建 Linux musl 静态非 PIE 的 `fdhub` / `fdnode`，显式开启 `embed-web` 并断言 `packages/web/dist/index.html`。
  - `build-image` 推送 `linux/amd64,linux/arm64` 的 `ghcr.io/<lowercase owner>/fdhub:<tag>`（稳定版追加 `:latest`）。
  - `release` 产出 4 个干净名二进制 + `install.sh` + `SHA256SUMS` 共 6 个附件，Release body 来自 `CHANGELOG.md` 当前版本段，并用 REST 断言 `prerelease` 与 `releases/latest`。
  - `scripts/check.sh` 覆盖 C1/C2/C4/C7–C11，负向自测能逐项拒绝违规；`mise run ci` 全部通过，Rust 与前端行覆盖率保持 100%。

### v0.1.12 Git 平台 issue 同步 ✅ 已完成
- **核心功能**：项目绑定 Git 平台与仓库后，在项目页拉取并展示平台的 open issue；点击「开始处理」即以该 issue 为初始上下文创建项目会话与独立 worktree，会话记录关联的 issue 编号与链接，GitHub / GitLab 共用同一套内部投影。
- **承接阶段**：`docs/PRODUCT.md` §10「Git 平台 issue 同步」；复用 v0.1.9 的 Git 平台对象（Hub 加密 Token）、项目仓库绑定与 node worktree 创建链路，及 v0.1.10 的会话启动流程。
- **子任务预估**：6 个（GitHub / GitLab issue 列表 API 与字段投影、Hub 拉取与缓存 / 持久化及可读错误、从 issue 创建项目会话并携带初始上下文、会话与 issue 关联展示、项目页 issue 列表与「开始处理」前端交互及 v2 原型更新、全量测试 / 覆盖率 / 文档同步）。
- **依赖**：v0.1.9 项目与 Git 工作区、v0.1.10 会话启动流程、v0.1.11 发布流水线（门禁与版本基线）。
- **版本类型**：minor
- **版本号**：v0.1.12
- **缺陷池 bug**：0 个（`docs/BUGS.md` 当前为空）
- **待确认项**：issue 拉取的分页 / 刷新策略与缓存时长；issue 列表是否只显示 open；从 issue 创建会话时的初始提示词模板与分支命名规则；是否需要本地持久化 issue 快照（规划默认：项目页实时拉取 + fresh worktree，会话保留 issue 元数据；设计核对时确认）。
- **不在范围**：GitHub / GitLab 之外的平台；issue 新建 / 编辑 / 关闭 / 评论回写；PR / MR 与 issue 的双向状态同步；但保留 GitHub / GitLab 现有 PR / MR 能力不变。
- **完成判据**：
  - 项目页可拉取并展示绑定的 GitHub / GitLab 仓库 open issue（标题、编号、状态、标签、链接），拉取失败给出可读原因且不破坏页面。
  - 点击「开始处理」创建归属该项目的会话：携带 issue 上下文启动 agent，node 在项目 worktree 机制下创建独立工作目录，会话详情显示关联 issue 的编号与链接。
  - 不引入逐 agent 适配；不读取或写入 agent 私有数据；不影响无项目会话与既有 PR / MR 合入流程。
  - 全部质量门禁通过，Rust 与前端行覆盖率保持 100%，`mise run ci` 逐项记录。
- **完成情况**：Git 平台 issue 列表与统一投影、`GET /api/projects/:id/issues` 快照端点、`issue_number` 创建会话与 `fd_issue_*` 元数据、项目页 Issues 面板与「开始处理」、对话页 issue chip 与看板编号、v2 原型 / E2E / 文档同步均已完成；顺手修复用户反馈的手机端快捷键提示与 HTTP 复制接入命令两个问题。

### v0.1.13 缺陷修复、交互收口与桌面节点构建 ✅ 已完成
- **核心功能**：修复 v0.1.12 发布后收集的用户反馈缺陷（对话事件实时回传、快捷键 / 命令面板 / 滚动交互、深色模式原生控件、新增编辑弹窗化、接入提示词与资源凭据、节点 agent 发现收口、审计日志详情），并补齐 Windows / macOS 桌面端 `fdnode` 构建与发布产物。
- **承接阶段**：`docs/PRODUCT.md` 的对话 / 资源 / 节点 / 审计相关功能与 `docs/BUGS.md` 缺陷池。
- **子任务预估**：9 个（对话事件实时回传、快捷键与滚动交互、深色控件与导航收口、表单弹窗化、接入提示词恢复、资源凭据、节点 agent 发现、审计日志详情、Windows / macOS 桌面端 `fdnode` 构建与发布产物）。
- **依赖**：v0.1.12 完成态。
- **版本类型**：minor
- **版本号**：v0.1.13
- **缺陷池 bug**：13 个（按 E 无法跳转到环境页（🟡）、快捷键提醒弹窗无入口（🟡）、新增/编辑表单应为弹窗而非页内展开（🟡）、「复制接入命令」缺少给 AI 的接入提示词（🟡）、节点只发现 opencode / opencode-v2，本机其他 agent 未出现在注册结果（🟡）、资源登记缺少账户/密码等凭据输入（🟡）、对话思考与工具调用未实时回传，需等整轮回复结束（🟡）、深色模式下浏览器原生控件（滚动条 / 下拉框）未适配（🟡）、命令面板点击外侧空白不关闭（🟡）、左侧栏资源分组不显示没有资源的环境（主环境）（🟡）、对话区向上翻看时自动回到底部（🟡）、审计日志信息过粗，看不出具体做了什么（🟡）、设置入口重复：左侧栏底部与右上角各有一个（🟢）——已由本步骤逐条写入新里程碑文档的 `## Bugs` 表，并在规划时从缺陷池删行）
- **不在范围**：桌面端 agent 操作电脑的 computer use 能力（S2 边界仍待确认）；其余新增功能。
- **完成判据**：
  - `## Bugs` 表 14 条全部 [x]。
  - Windows / macOS 桌面端 `fdnode` 构建通过并随 Release 发布。
  - 全部质量门禁通过，Rust 与前端行覆盖率保持 100%。
- **完成情况**：9 个子任务全部完成；14 条用户反馈与 7 条第 1 轮审查发现、7 条第 2 轮复核全部关闭（Bugs 表 30 条全部 [x]），Windows / macOS / Linux 全平台 `fdnode` 构建、Hub 托管二进制下载、安装脚本服务注册与自升级落地；`mise run ci` 逐项通过（Rust 行覆盖率 20109/20109 = 100%，前端 Lines 100% 1695/1695），`scripts/check.sh` failed_gates=0。

### v0.1.14 资源工作台真实打开（SQL / SSH / S3 / SFTP / Redis） ✅ 已完成
- **核心功能**：把资源工作台的静态 mock 改为真实执行：浏览器经 Hub 打开环境内在线节点的资源连接，支持 SQL 查询（MySQL / MariaDB / PostgreSQL / SQLite / ClickHouse / MSSQL，方言默认自动探测并可按方言使用强类型驱动）、SSH 终端、S3 对象浏览与下载、SFTP 文件浏览 / 上传 / 下载、Redis key 浏览与值查看，并补齐终端交互细节；凭据由 Hub 加密保存，只在 Hub 与 node 之间的隧道内下发，页面不接触明文。节点选择规则：资源可选绑定执行节点（`fd_node`）——绑定后工作区资源标签与会话内标签都必须走该节点，节点离线明确报错；未绑定时工作区资源标签按资源所属环境选择在线节点（多个时下拉，默认首个在线或上次成功节点），带会话上下文的标签沿用该会话的 `fd_node_id`，节点离线时明确提示、不静默漂移。资源与对话统一在工作区以标签页打开，资源标签不需要先开会话。
- **承接阶段**：`docs/PRODUCT.md` 待规划项「Resource workbench 真实执行层（SQL / SSH / S3 后端）」；参考 `../REX` 的 Agent 隧道与协议连接器实现。
- **子任务预估**：6 个（资源连接配置模型、Hub↔node 外联隧道、node 连接器 SSH/SFTP/SQL 方言/S3/Redis、工作台 API 与审计、Web 工作台与终端交互、文档原型与全量门禁）
- **依赖**：v0.1.13 完成态。
- **版本类型**：minor
- **版本号**：v0.1.14
- **缺陷池 bug**：1 个（本地节点注册到远程 Hub 后心跳反复失败（🟡）——已由规划步骤逐条写入新里程碑文档的 `## Bugs` 表，并在规划时从缺陷池删行）
- **不在范围**：Mongo / SIP、Oracle（依赖 OCI，不满足 musl 静态发布策略）、电脑操作 / S2 能力边界、把资源终端暴露给 agent。
- **本版本纳入**（2026-12-29 用户确认）：Redis、文件 / SFTP、更多 SQL 方言（MySQL / MariaDB / PostgreSQL / SQLite / ClickHouse / MSSQL）与终端交互细节；SIP 与跨端拓扑暂不纳入。
- **完成判据**：
  - 资源工作台可按资源类型真实连接环境内在线节点，SQL 查询返回真实结果，SSH 终端可交互，S3 可列出对象；离线节点 / 错误凭据给出可读错误。
  - 凭据只在 Hub 与 node 之间加密传输，浏览器、日志与审计不出现明文；SQL 只读模式在执行层拒绝写语句与多语句。
  - 会话内资源停靠面板复用同一后端能力；全量门禁通过，Rust 与前端行覆盖率保持 100%。
- **完成情况**：6 个子任务全部完成；Bugs 表 7 条（含缺陷池 1 条）全部 [x]，第 1 轮审查 4a/4b/4c/4d 全部通过（零发现）；`mise run ci` 逐项通过（Rust 行覆盖率 27272/27272 = 100%，前端 Lines 100% 2070/2070），`scripts/check.sh` failed_gates=0。

### v0.1.15 缺陷池收口与会话附件上传 ✅ 已完成
- **核心功能**：清空 v0.1.14 发布后沉淀的 18 条缺陷与 2 条用户后续反馈（SQL 只读安全与方言正确性、资源工作台连接器与面板交互、节点基本信息与 `fdnode -V` 构建信息、Hub / node 日志可观测性与节点日志查看、GitHub OAuth 配置引导与切换 Agent、Git 项目对话异常、资源编辑入口缺失），并新增「用户往会话上传文件 / 附件作为对话输入」能力。
- **承接阶段**：`docs/BUGS.md` 缺陷池（v0.1.14 提出）与 `docs/PRODUCT.md` 待规划项「用户往会话上传文件 / 附件作为对话输入」。
- **子任务预估**：7 个（SQL 安全与正确性、资源连接器与面板、节点信息与版本、日志与查看入口、OAuth 引导与切换 Agent、会话文件 / 附件上传、文档原型与全量门禁）。
- **依赖**：v0.1.14 完成态。
- **版本类型**：minor
- **版本号**：v0.1.15
- **缺陷池 bug**：18 个（SQL 只读模式在 MSSQL 下可被 SELECT INTO 绕过（🔴）、SFTP 下载未限制文件大小（🟡）、S3 对象列表缺少分页加载（🟡）、工作台面板切换资源标签时未重连通道（🟡）、SQLite 资源仅填写路径时被地址必填校验拒绝（🟡）、SQL 空结果集不返回列名（🟡）、SQL 不支持的列类型静默显示为 NULL（🟡）、ClickHouse 查询带尾部分号时 FORMAT JSON 拼接失败（🟡）、SSH / SFTP 跳过主机密钥校验（🟡）、大响应在检查 10 MiB 上限前整包读入内存（🟡）、SQL 只读判别拒绝 WITH 开头的只读 CTE 查询（🟢）、S3 自定义 endpoint 带路径前缀时被丢弃（🟢）、节点未上报机器基本信息且页面不展示（🟡）、fdnode -V 输出缺少 git commit hash 等构建信息（🟢）、GitHub OAuth 未配置时直接报错且无产品内配置/引导入口（🟡）、工作区资源标签存在两层标签栏且 SSH 终端未铺满面板（🟡）、切换 Agent 报 switch_agent requires fd_work_dir（🟡）、Hub 与 node 日志过于简略且 node 日志无处查看（🟡）——已由规划步骤逐条写入新里程碑文档的 `## Bugs` 表，并在规划时从缺陷池删行）；另有用户反馈 2 条（绑定 Git 的项目下对话异常（🔴）、资源页面缺少编辑入口（🟡））已直接登记到里程碑 Bugs 表。
- **不在范围**：`docs/PRODUCT.md` 的其余待规划功能（agent 产物回传、蜂群、computer use、批准规则细化、项目落点环境提交前硬约束等）；Mongo / SIP / Oracle 等资源类型；ACP 边界与阶段 0 决策不做改动。
- **完成判据**：
  - `## Bugs` 表 20 条全部 [x]，每条均以可失败命令复验。
  - Hub 输出带会话 / 节点上下文的可读业务日志，node 日志可在节点页查看或导出。
  - 用户可在对话输入区上传文件 / 附件并随消息发送给 agent。
  - 全量门禁通过，Rust 与前端行覆盖率保持 100%。
- **完成情况**：7 个子任务全部完成；Bugs 表 32 条（缺陷池 18 条、用户反馈 9 条、审查轮发现 5 条）全部 [x]；3 轮审查后全部通过（第3轮 4a/4b/4c/4d 均 ✓，零新增发现）；门禁逐项通过（Rust 行覆盖率 all features 29815/29815 = 100%、hub without embed-web 19148/19148 = 100%，前端 Lines 100% 2344/2344、Functions 100% 1024/1024），`scripts/check.sh` failed_gates=0（仅 C9 WARN，无 gh --json 使用）。

## 发布流程

- 远端唯一 workflow 是 `.github/workflows/release.yml`：`push.tags: ['v*']` 或手动 `workflow_dispatch`（输入已存在的 tag）触发；PR 与 main 推送不触发。所有 checkout 共用 workflow 级 `RELEASE_TAG`（`github.event.inputs.tag || github.ref_name`）。
- Linux 门禁与构建任务直接在 Ubuntu 24.04 runner（`ubuntu-24.04` / `ubuntu-24.04-arm`）宿主上执行，不再嵌套 `debian:trixie` 容器；按需 `sudo apt-get` 安装 git / gcc / make / python3 / file / readelf / `zstd` / `musl-tools`，不再执行 ubuntu runner 的「腾磁盘」。`build-image` 需要 Docker daemon、`release` 预装 gh，同样在 `ubuntu-24.04` host 上运行。
- 门禁在产线内执行，步骤名逐项映射 `mise.toml [tasks.ci].depends`：`gate-web` 先产出唯一 `web-dist`（含 `bun install` 缓存）；`gate-static` 与 `gate-coverage` 都 `needs: [gate-web]` 并下载真实 dist（`gate-static` 的 embed-web clippy 不再吃占位页，`gate-coverage` 用 `bash scripts/cov-gate.sh` 守 100% 行覆盖）。CI 直接调用 cargo / bun / 脚本，不安装也不调用 mise。
- 门禁全绿后：`build-frontend` 校验 `web-dist`；`build-binaries` 在 `ubuntu-24.04` / `ubuntu-24.04-arm` 原生构建 `x86_64-unknown-linux-musl` 与 `aarch64-unknown-linux-musl` 静态非 PIE 的 `fdhub` / `fdnode`（显式 `--features foundry-hub/embed-web`）；`build-desktop` 在 `macos-15-intel` 上构建 darwin-amd64 并交叉编译 darwin-arm64（避免 GitHub arm64 runner 排队取消），在 `windows-latest` 构建 windows-amd64.exe；只 `needs` 门禁、不等 `build-frontend`，原生产物用 `--version` 冒烟、交叉产物校验 Mach-O 架构。
- `package-node-binaries` 归拢 `dist/amd64/fdhub`、`dist/arm64/fdhub` 与 `dist/nodes/fdnode-*`（全部平台）；`build-image` 推送 `ghcr.io/<lowercase owner>/fdhub:<tag>`（稳定版追加 `:latest`，支持 `linux/amd64,linux/arm64`）。macOS / Windows 暂不跑 `fdnode` 全量测试：`apps/node` 的测试 fixture 含 POSIX shell 脚本，尚未适配 Windows。
- `release` 生成 10 个附件（`fdhub` × `linux-amd64` / `linux-arm64`、`fdnode` × `linux` / `darwin` 双架构与 `windows-amd64.exe`、`install.sh`、`install.ps1`、`SHA256SUMS`），生成后执行 `sha256sum -c SHA256SUMS`；Release body 从 `CHANGELOG.md` 当前版本段抽取，并用 REST 断言 `prerelease` 与 `releases/latest`。
- 本地日常守卫仍是 `mise run ci`，逐项记录命令 / 阈值 / 实际值；`scripts/check.sh` 额外守卫 C7（发布流水线策略、Ubuntu host 与下游依赖）、C8（Rust 组件）、C9（`gh --json` 字段真实性）、C10（前端单点构建、Linux musl 与桌面目标拆分）、C11（硬阻断）及负向自测。
- 镜像内置全部平台 / 架构的 `fdnode`，由 Hub 按节点平台下发；Windows / macOS 的 computer use 真机能力不在本项目范围（S2 待确认）；`install.sh` 负责 Linux / macOS 的下载、校验、安装并注册用户级常驻服务（systemd user / launchd），`install.ps1` 负责 Windows 的下载、校验、安装与登录计划任务注册；后续版本升级由 `fdnode` 自己向 Hub 比对版本、下载校验并替换重启。

## 体验改进候选（待用户核对）

2026-12-24 夜间推进 v0.1.8 时记录，**未落地**，已逐条核对代码：

1. **引导链路缺显式下一步**：环境页空态没有「下一步：接入节点 / 创建项目」的 CTA，用户得自己回环境详情找令牌。
2. **准入令牌只能取一次**：令牌只在创建弹窗那一刻可复制，刷新后不可再见；产品边界禁止 Hub 存明文，建议创建后弹窗常驻直到用户确认已保存。
3. **错误文案可读性**：Hub `AppError` 多为英文短语，前端直接透出；建议映射为中文可操作提示 + 下一步。
4. **首次空态缺「三步上手」**：项目 / 环境 / 会话全空时给三步卡片（建环境 → 建项目 → 起会话），原型未定义该态，需用户点头。


## 调研记录：蜂群模式（Swarm）

2026-12-24 用户问「蜂群模式 Swarm 适合我们的场景吗？」，结论：**现在不做**，仅记录备查。Swarm 式 agent 编排与 Foundry 的主轴（项目 / 任务 / 环境）不直接匹配；若将来要做并行，也应是**任务级并行**（同一项目多任务并行派发），不是 agent 蜂群。详见记忆 `swarm-product-evaluation.md`。

2026-12-28 用户看 DSH Go（https://go.chimneys.ai/）后裁定「蜂群（Hive / Swarm）」「跨端蜂巢图」记为 TODO（见下节），上段「现在不做」结论作废。

## TODO（待规划，来源 DSH Go）

- **蜂群（Hive / Swarm）**：**一个会话支持蜂群模式：多个 agent 协同处理同一个任务**（2026-12-28 用户裁定方向）。参考 DSH Go 的「跨设备蜂巢协作」（跨端蜂巢图、分工任务板、等你决定集中审批），但 Foundry 形态是**会话级**而非跨设备群。记为 TODO；规划前须先核对与已定边界的冲突（只接 ACP、Hub 不 spawn agent、node 管生命周期、会话固定工作目录 / worktree）。
- **跨端蜂巢图**：节点 / agent 跨设备拓扑可视化。2026-12-28 用户裁定记为 TODO。
