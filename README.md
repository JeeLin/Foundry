# Foundry

Foundry 是个人自托管的项目平台：远程节点主动接入后，在页面上能看到节点与 AI agent、建立会话、按项目派任务，并统一处理通知、审计和环境配置。
产品主轴是**项目**，不是设备，也不是 agent。agent 只是执行细节。

当前 `main` 是从空根切出的干净孤儿分支，只保留本轮设计产物；旧的 `develop` 与 `agent/*` 分支仅作参考，旧实现、旧文档、旧目录结构不继承。生产代码将按 `docs/DEVELOPMENT.md` 的里程碑重新实现。

## 许可证

Foundry 使用 Apache License 2.0，详见 `LICENSE`。

## 当前文档

- `docs/PRODUCT.md`：产品边界、核心概念、信息架构、功能规格和实现状态。
- `docs/CONFIRMATIONS.md`：设计确认单；`已定` / `待确认` / `待办` / `作废` 的真相源。
- `docs/DEVELOPMENT.md`：开发文档与里程碑划分。
- `AGENTS.md`：仓库事实、阶段 0 决策、编码与流程约定。
- `docs/design-prototype-final/index.html`：当前交互原型，像素 / 布局真相源。
- `docs/design-prototype-final/README.md`：原型 E2E 参考，覆盖点击点、预期结果、生产实现差异与截图。
- `docs/design-prototype-final/shots/`：原型截图。

## 打开原型

直接用浏览器打开：

```text
docs/design-prototype-final/index.html
```

也可以加 hash 直达场景，例如：

```text
#/workspace
#/projects
#/environments
#/task
#/notifications
#/audit
#/settings
#/login
#/setup-password
#/setup-done
```

顶部原型栏可以切换场景和主题；`docs/design-prototype-final/README.md` 记录每条完整操作路径。

## 重新实现

本轮按干净 `main` 重新实现，不复用旧代码。规划时遵循：

- 底层到上层、核心到周边、通用到特用。
- 一次只规划一个里程碑。
- 只有方案审核需要人工确认；其余步骤自动推进。
- Rust 前端命令使用 `bun`；Rust 门禁通过 `mise exec --` 或 `mise run` 执行。
- Rust 与前端行覆盖率门槛都是 100%。

首个规划见 `docs/DEVELOPMENT.md`。确认后才会进入对应实现。
