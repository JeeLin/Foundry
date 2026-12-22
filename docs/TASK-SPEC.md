# Foundry ↔ mdflow 适配规则

本文件只定义 Foundry 对 mdflow 的适配规则，不复制 mdflow 流程全文；mdflow 文档是任务流程状态唯一真相源。

## 只读投影

- Foundry 从项目任务读取 `fd_step`、`fd_review`、`fd_bugs`、`fd_report`、`fd_git_ref`、`fd_events`，并展示在任务抽屉与通知上下文。
- 任何 Foundry 写操作不得修改 `.mdflow/`；不以平台任务状态驱动 mdflow GUARD，也不把 Bugs 表逐条拆成 Foundry 子任务。

## 调度事件

- 审批 / 拒绝 / 完成 / 失败经 `/api/tasks/:id/decision` 转成持久化通知与审计记录，不调用 node 执行，不中转权限确认。
- 事件对象沿用项目任务 id，时间线 irreversible 追加，不编造进度百分比。

## 资源授权

- 环境资源通过 `fd_sensitive` 与 `fd_task_grants` 标记敏感性与任务授权；默认拒绝，未授权资源可见但不可进入 MCP 候选。
- 任务授权是资源 MCP 暴露后的第二层开关，不替代本机确认，也不放宽 S2 能力边界。

## UI 对齐

- 桌面与手机端 UI 逐项对照 `docs/design-prototype-final/index.html` 与 `docs/design-prototype-final/README.md`。
- 手机端顶部提供环境、项目、会话、搜索快捷入口，沿用 W3 抽屉规则，不引入底部导航。
