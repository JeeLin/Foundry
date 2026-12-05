# AGENTS.md

只写「不读就会做错」的事。

## 当前状态（先认清，别按空仓库的假设动手）

- 产品名 **Foundry**（个人自托管项目平台；agent 只是执行细节）。2026-11-29 从 AgentFleet 彻底改名：产品/仓库/包名/前缀 `fd_`/`fd-` 全部对齐；CHANGELOG 的 [0.1.0] 历史条目按用户裁定保留当时原名。

- 当前分支 `develop`，是从空根切出的孤儿分支（无父提交）；起始提交 `dd23c02 chore: start over on a clean root`，v0.1.0 骨架与门禁已在其后提交。
- 仓库现在已有 Rust workspace、hub crate、Vue 3 + Bun 前端骨架、mise / CI / `scripts/check.sh` 门禁；里程碑的准确状态以 `.mdflow/milestones/` 为准（该目录 gitignored，属于本地流程产物）。
- 旧 `main` 完整保留，但它的文档、约束编号、目录结构、代码一律不继承——用户明确裁定。
- 仓库事实以文件树为准；根目录地图见 `docs/DEVELOPMENT.md`，产品边界见 `docs/PRODUCT.md`。

## 产品是什么

个人自托管的项目平台：设备装一次接入，页面上能看到设备 / agent 并对话，之后按项目派任务、看进度、接 git 平台。
主轴是**项目**，不是设备 / agent。基本原则：**易用好上手**，复杂度是敌人。

## 阶段 0 已拍板的决策（不要重新讨论，照做）

1. 节点主动外联；Hub 没有入站端口。
2. `agent` 只指 AI agent；设备进程叫 node，二进制 `fdnode`。
3. 只接 ACP；不支持的 agent 不接入，不自己写适配器。
4. 不代装、不查安装环境、不自动升级；支持清单编译进二进制，随版本发布，不联网不更新。
5. 发现 = 扫描 + 手填 bin + 页面重新扫描；2s `initialize` 握手判三态（没找到 / 起不来 / 能用）。
6. Hub 不 spawn agent 进程，node 管生命周期。
7. 权限确认只在本机应答，绝不经 Hub 中转。
8. 不给 agent 提供 fs / terminal host capability。
9. 单用户：Web = 密码 + cookie；node = 密钥对 + 指纹；两套身份互不签发。
10. SQLite 开库设 `journal_mode=WAL` 和 `busy_timeout`。
11. 生产代码禁 `unwrap` / `expect` / `panic!` / 裸切片 / `let _ =` 吞错。非必要不使用 `panic` 等会直接退出的代码（测试断言除外）：错误要向上传递并给出可读原因，不能让进程直接退出。
12. 会话导入只用 `session/list` + `session/resume`，**不读 agent 私有数据库、不回放历史消息**。
13. 类型投影：字段名照抄 ACP、枚举不重命名、我们加的字段带 `fd_` 前缀。
14. 深色、等宽、高信息密度、键盘优先；不编进度百分比、不做打字机、不做气泡头像。

## 写代码时就要遵守的约定

- 所有 Rust 依赖都收敛到根 `Cargo.toml` 的 `[workspace.dependencies]`：版本与来源只在根声明一次，子 crate 一律 `xxx.workspace = true`，不得在子 crate 里直接写版本号、git、path 或 source；dev/build 依赖同样适用。
- 前端命令用 `bun`，不用 `npm run`。
- 本地 dev Hub 的 bind 地址只允许一个真相源：`packages/web/dev-hub.config.json`；`mise.toml` 只允许保留与其一致的镜像值，前端代理必须从 JSON 派生，不得再写死端口。
- 编译期嵌入必须保证 `FD_WEB_DIST` 在所有 build.rs 返回路径上都已发出，避免 `include_dir!` 报无关错误。

## 流程要求（用户明确裁定）

- 只有**方案审核**需要人工确认（里程碑规划、设计核对结论）；其余步骤按流程自动推进，不逐步等待。
- 行覆盖率门槛 **100%**，Rust 与前端都适用。
- `mise run ci` 要逐项记录命令 / 阈值 / 实际值，不能用聚合命令代替逐项记录。
- **跑 Rust 门禁必须走 `mise exec -- <command>`（或 `mise run <task>`），不要裸跑 `cargo` / `bash scripts/cov-gate.sh`。** 裸 shell 里的 rustc 是 1.100.1，而 `mise.toml` 钉的是 1.99.0；1.100.1 下 `cargo llvm-cov` 的合并 `--text` 报告会稳定吐出 49 行**假未覆盖**（`);` / `?` 续行），表现为「恒定的 49 行、行号随编辑漂移、换回 1.99.0 即 100%」——不是真回归，别去补测试。
