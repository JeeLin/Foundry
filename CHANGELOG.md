# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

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
