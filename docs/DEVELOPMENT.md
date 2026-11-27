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

## 能力 → 里程碑映射

（规划后逐条填写，PRODUCT.md 每项功能必须有里程碑承接，反之亦然）
