# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.2.0] - 2026-11-27

### Added

- 设备接入后端闭环：node 用 ed25519 设备密钥对主动外联 Hub，hello 握手验签登记、心跳保活、断线置 offline，SQLite 四表落库（WAL + busy_timeout）。
- 线上协议与身份：`HelloPacket`/`HeartbeatPacket` 携带公钥与签名，Hub 从公钥重派生 node_id/fingerprint，拒绝伪造/篡改/未登记 heartbeat；canonical 字符串用 `len|value` 消除数组边界歧义。
- 可靠握手：私钥 0600 持久化、flush/sync；HelloAck 类型解码 + 5 秒超时等待；Hub 仅允许回环 bind，默认端点 `protocol::DEFAULT_HUB_BIND` 单一真相源。
- 质量门禁：`scripts/cov-gate.sh` 改用 text 行级报告（绕开 cargo-llvm-cov summary counter 与自身行级数据不一致），clean fail-closed；新增 `crates/test-support` 共享 TempDb。

### Fixed

- 覆盖并修复首轮审查的 4 个🔴（私钥持久化、heartbeat 验签、指纹保留、ack 超时）及后续多轮审查发现，共 39 条 Bugs 全部验证通过。
- heartbeat 的 `last_heartbeat` 写入 Hub 接收时间而非客户端签名时间，防止历史心跳重放刷新在线状态。

## [0.1.0] - 2026-11-27

### Added

- Rust workspace：单 crate `hub` 骨架，`build.rs` 把前端 dist 编译期嵌入二进制并提供 `index_html()` / `asset(path)` 查询接口。
- Vue 3 + Bun 前端工程：Vite 开发服务（bind `0.0.0.0:3002`）、`/api` `/healthz` `/ws` 代理与 `/login` `/setup` GET/HEAD bypass（热更新不被旧 dist 顶掉）；Hub 代理地址单一真相源 `packages/web/dev-hub.config.json`，Hub 自身只绑回环。
- 质量门禁：`mise.toml`、`scripts/check.sh`（C1-C6 + 负样本自检）、`.github/workflows/ci.yml`；Rust 与前端行覆盖率均 100%，逐项记录命令/阈值/实际值。
- 工具链：`mise [tools]` 固定 `rust=1.99.0` / `bun=latest` / `node=24`，本地与 CI 同一份配置。
- 文档：五阶段路线、阶段 0 技术/前端设计、单用户流程审核约定。

### Changed

- AgentFleet 从旧 `main` 独立为新孤儿分支 `develop`，产品按五阶段重写，不继承旧文档/约束编号/代码。
- 飞书定位为阶段 3 通知通道（收件箱是唯一数据源），agent 资源访问留到阶段 4 REX。
