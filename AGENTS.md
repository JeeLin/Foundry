# AGENTS.md

只写「不读就会做错」的事。

## 当前状态（先认清，别按旧仓库续写）

- 产品名 **Foundry**：个人自托管的 agent 调度台；主轴是**对话**；项目（归属会话、绑 Git 仓库与合入方式、决定默认做法）已按 §32 回归，「标签」概念已下线；环境、资源 / MCP 与批准规则属于环境作用域。
- 已按对话优先定位实现 Rust workspace（`apps/hub`、`apps/node`、`crates/*`）与前端（`packages/web`）；项目按 §32 的新模型实现（任务即项目会话，不恢复旧静态 `project_tasks` / 任务抽屉 / 环境配置同步）。未发布阶段代码与 SQL 均不兼容旧版：schema 直接重建、旧模块 / 旧 API / 旧视图直接删除，不保留迁移链、回填或兼容层（§32）。
- 设计产物：`docs/design-prototype-v2/`（v2 可点击原型、E2E 参考、截图、`shot.sh`）、`docs/CONFIRMATIONS.md`、`docs/PRODUCT.md`、`docs/DEVELOPMENT.md`、`README.md`、`AGENTS.md`。
- 旧 `develop`、`agent/*` 分支与远端分支只作参考；旧文档、约束编号、目录结构、代码一律不继承。
- 仓库事实以文件树为准。产品边界见 `docs/PRODUCT.md`；设计状态以 `docs/CONFIRMATIONS.md` 为准；原型像素 / 布局真相源是 `docs/design-prototype-v2/index.html`；E2E 路径真相源是 `docs/design-prototype-v2/README.md`。
- `docs/CONFIRMATIONS.md` 中 `待确认` 的项不得擅自写成 `已定`；当前主要是 S2 与 ACP Registry 细节。W3、S3、L1/L2/L3、§31（对话入口部分）与 §32（项目回归、Git 平台、固定工作区、会话步骤真相源）已确认。

## 产品是什么

个人自托管的 agent 调度台：节点装一次接入，打开就是对话；选 agent、模型提供商、模型和项目（可选，无项目也可）即可开始，agent 在节点上执行，结果回到 Hub。
主轴是**对话**；项目组织会话并绑定 Git 仓库 / 合入方式 / 默认做法；节点、资源 / MCP、批准规则属于环境。基本原则：**易用好上手**，复杂度是敌人。

## 阶段 0 已拍板的决策（不要重新讨论，照做）

1. 节点主动外联；Hub 没有入站端口。
2. `agent` 只指 AI agent；设备进程叫 node，二进制 `fdnode`。
3. 只接 ACP；不支持的 agent 不接入，不自己写适配器。
4. ACP Registry 指 Agent Client Protocol Registry；Foundry 的目标是像 IDEA / Zed 一样做通用 ACP 客户端，使用 registry 元数据，不为具体 agent 软件写适配逻辑；首版消费形态待确认。
5. 不代装、不查安装环境、不自动升级；registry 元数据只能作为发现 / 展示 / 启动参数的来源，不自动触发安装或升级。
6. 发现 = 扫描 + 手填 bin + 页面重新扫描；2s `initialize` 握手判三态（没找到 / 起不来 / 能用）。
7. Hub 不 spawn agent 进程，node 管生命周期。
8. 权限确认经 Hub 在会话内应答（2026-12-24 重新定位裁定取代本条；node 侧硬边界仍生效，bypass 只免去等待用户批准）。
9. 不给 agent 提供 fs / terminal host capability。
10. 单用户：Web = 密码 + cookie；node = 密钥对 + 指纹；两套身份互不签发。
11. SQLite 开库设 `journal_mode=WAL` 和 `busy_timeout`。
12. 生产代码禁 `unwrap` / `expect` / `panic!` / 裸切片 / `let _ =` 吞错。非必要不使用会直接退出的代码（测试断言除外）：错误要向上传递并给出可读原因。
13. 会话导入只用 `session/list` + `session/resume`，**不读 agent 私有数据库、不回放历史消息**。
14. 类型投影：字段名照抄 ACP、枚举不重命名、我们加的字段带 `fd_` 前缀。
15. 深色、等宽、高信息密度、键盘优先；不编进度百分比、不做打字机、不做气泡头像。

## 措辞与边界

- 使用「私有网络 / 远程节点主动外联接入」，不要出现敏感网络措辞。
- 桌面端「SkyDrive 类」能力不是网盘 / 文件同步，而是接入的 Windows / macOS 桌面端由 agent 直接操作电脑。
- S2（允许操作哪些电脑能力）仍未确认；S3（本机确认策略）已确认；不得借「直接操作电脑」绕过阶段 0 决策，不得擅自实现文件系统 / 终端 / 进程管理。
- 环境只负责节点归属、资源 / MCP 归属、可选批准规则和默认环境；资源 / MCP 跟着会话所在环境走；敏感资源按会话授权。项目负责会话归属（`project_id`，0 或 1 个）、多环境候选（至少 1 个）、可选 Git 仓库 / 平台 / 合入方式与默认做法；项目只归档 / 恢复不删除，无 `node_selector`（§32）。
- Foundry 托管会话的步骤 / 流程状态以 Hub DB（`session_steps` 表 + 会话 `fd_step_*` 元数据，来自 ACP `plan` 通知）为唯一真相源；Foundry 不读不写项目仓库里的 `.mdflow/` 文件（2026-12-25 §32 推翻旧规则）。边界：开发者在本仓库手动用 `/mdflow` 技能开发 Foundry 本身时，仍按 `.mdflow/milestones/` 文档流转。

## 写代码时就要遵守的约定

- Rust 依赖全部收敛到根 `Cargo.toml` 的 `[workspace.dependencies]`；子 crate 一律 `xxx.workspace = true`，不得在子 crate 写版本号、git、path 或 source；dev / build 依赖同样适用。
- 前端命令用 `bun`，不用 `npm run`。
- 前端 Vite 仅用于本地调试，监听 `0.0.0.0:3002`，可由 `VITE_PORT` 覆盖，并代理到 Hub；发布时前端文件编译期嵌入 Hub 二进制（`embed-web` feature，默认关闭，发布构建必须显式开启），不单独部署。Hub 默认 `0.0.0.0:8080`，可由 `FDHUB_BIND` 覆盖；Docker 默认暴露 `8080`。
- 编译期嵌入（`embed-web` 开启时）必须保证 `FD_WEB_DIST` 在所有 `build.rs` 返回路径上都已发出，避免 `include_dir!` 报无关错误；未开启时 `build.rs` 不读前端产物。
- 测试只断言用户可见行为：禁止 `wrapper.vm` 白盒内部断言、禁止直调生产不可达的 guard / 抛异常的 getter / object-shaped payload 直调来凑覆盖率；不可达分支应删除，覆盖率不足用真实 DOM 行为补。
- 前端 UI 改动必须逐项对比 `docs/design-prototype-v2/index.html` 与 `docs/design-prototype-v2/README.md`，包括 `show()` 的场景切换是否真的显示目标元素。空白截图不能当布局真值。
- 里程碑里的每条 finding / bug 都必须真正修复并用可失败命令复验；禁止仅把 `[x]` 或写「用户裁定不修」当作关闭依据。只有用户明确说过「不修」才能跳过，并要在描述里保留原话与理由。
- 远端 CI / 发布只有一个 `.github/workflows/release.yml`：仅 `v*` tag 与 `workflow_dispatch` 触发，不接 PR / main 推送；门禁步骤名逐项映射 `mise.toml [tasks.ci].depends`，CI 直接调用 cargo / bun / 脚本，不安装也不调用 mise。
- 发布产物固定为 Linux musl 双架构静态 `fdhub`、Linux / macOS / Windows 的 `fdnode`、GHCR 多架构镜像（镜像内置全部平台 `fdnode`）与 GitHub Release 的 10 个附件（含 `install.sh`、`install.ps1` 与 `SHA256SUMS`）；`scripts/check.sh` 的 C7–C11 与负向自测守卫这套策略，改动流水线必须同步并跑 `mise run check`。
- 提交信息（subject 与 body）一律用英文 ASCII，不用中文、emoji 或非 ASCII 标点；不要添加 `Co-Authored-By` trailer，其余 trailer 遵循已有历史。

## 流程要求（用户明确裁定）

- 只有**方案审核**需要人工确认（里程碑规划、设计核对结论）；其余步骤按流程自动推进，不逐步等待。
- 行覆盖率门槛 **100%**，Rust 与前端都适用。
- `mise run ci` 要逐项记录命令 / 阈值 / 实际值，不能用聚合命令代替逐项记录。
- **跑 Rust 门禁必须走 `mise exec -- <command>`（或 `mise run <task>`），不要裸跑 `cargo` / `bash scripts/cov-gate.sh`。** 裸 shell 的 rustc 与 `mise.toml` 钉住的版本可能不一致；覆盖率异常先检查工具链，不要盲目补测试。
- 使用 mdflow-planner 时一次只规划一个里程碑；规划结果写入 `docs/DEVELOPMENT.md`，同步更新 `docs/PRODUCT.md` 功能状态，并等待用户确认后才算完成。
