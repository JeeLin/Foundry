# Foundry 开发文档

本文件记录开发约定与里程碑划分。产品边界见 `docs/PRODUCT.md`；设计确认状态见 `docs/CONFIRMATIONS.md`；原型与 E2E 见 `docs/design-prototype-final/`。

## 开发基线

- 当前 `main` 是干净孤儿分支，生产代码从零开始。
- 旧 `develop` / `agent/*` 仅作参考，不继承旧实现、旧文档和旧目录结构。
- 当前无 `.mdflow/milestones/`，版本基准从 `v0.1.0` 开始。
- 一次只规划一个里程碑；方案审核需要用户确认。
- Rust 与前端行覆盖率门槛均为 100%。
- Rust 门禁必须走 `mise exec -- <command>` 或 `mise run <task>`。
- 前端 UI 的像素 / 布局真相源是 `docs/design-prototype-final/index.html`，操作路径真相源是 `docs/design-prototype-final/README.md`。
- 产品实现大阶段见 `docs/PRODUCT.md` 第 5 节；每个里程碑必须明确承接其中一个阶段，不跨阶段混做。

## 里程碑划分

### v0.1.0 工程骨架与质量门禁 🔄 当前（待用户确认）
- **核心功能**：在干净 `main` 上建立可运行、可测试、可打包的最小工程骨架与质量门禁。
- **子任务预估**：5 个
  1. 根目录工程初始化：`.gitignore`、`mise.toml`、CI、`scripts/check.sh`、文档地图。
  2. Rust workspace 与 hub 最小服务：统一依赖收敛、SQLite WAL / busy_timeout、健康探针。
  3. Vue 3 + Bun 前端骨架：`packages/web/dev-hub.config.json` 单一 bind 真相源、代理从 JSON 派生。
  4. 编译期嵌入：所有 `build.rs` 返回路径都发出 `FD_WEB_DIST`，最小静态页面可由 hub 提供。
  5. 质量门禁：Rust / 前端 100% 行覆盖率、`mise run ci` 逐项命令 / 阈值 / 实际值记录、`mise exec --` Rust 门禁。
- **依赖**：无；这是后续 node、环境、项目、工作区等功能的底层基础。
- **版本类型**：minor
- **版本号**：v0.1.0
- **覆盖的功能状态**：`docs/PRODUCT.md` 中「工程与质量基线」的 `[已规划]` 项。
