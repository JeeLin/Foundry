# Foundry ↔ mdflow 适配规则

本文件只定义 Foundry 对 mdflow 的适配规则，不复制 mdflow 流程全文；mdflow 文档是任务流程状态唯一真相源。

## 只读投影

- mdflow 流程文档降级为仓库里的流程文件；Foundry 只读、不反向写入。
- 任何 Foundry 写操作不得修改 `.mdflow/`；不以流程状态驱动 mdflow GUARD。

## 调度事件

- 会话权限确认经 Hub 在会话内应答（`POST /api/sessions/:id/permission/decision`），写确认事件、通知与审计记录；node 侧硬边界仍生效。
- 事件时间线追加，不编造进度百分比。

## 资源授权

- 环境资源通过 `fd_sensitive` 与 `fd_session_grants` 标记敏感性与会话授权；敏感资源默认拒绝，按会话授权（`POST /api/sessions/:id/resources/:resource_id/grant`）。
- 会话授权是资源 MCP 暴露后的第二层开关，不替代权限确认，也不放宽 S2 能力边界。

## UI 对齐

- 桌面与手机端 UI 逐项对照 `docs/design-prototype-v2/index.html` 与 `docs/design-prototype-v2/README.md`。
- 手机端不引入底部导航，沿用 W3 抽屉规则。
