# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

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
