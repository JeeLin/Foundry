# Foundry

Foundry 是个人自托管的 agent 调度台：节点主动外联接入后，打开页面就是对话；选择 agent、模型提供商、模型和项目（可选）即可开始，agent 在节点固定工作目录中执行，结果回到 Hub，并统一处理权限确认、步骤进度、Git 合入、通知与审计。
主轴是**对话**；全局对象包括 Git 平台、模型提供商、技能与用户偏好；项目绑定会话（0 或 1 个）并指定环境候选、Git 仓库、合入方式与默认做法；节点 / 资源 MCP / 批准规则属于环境。旧的 `develop` 与 `agent/*` 分支仅作参考；旧实现与旧文档不继承。非 `在跑` 状态可在会话中途换模型（ACP 热切换或重启恢复）或同节点换 agent（同工作目录、摘要续接）。

## 许可证

Foundry 使用 Apache License 2.0，详见 `LICENSE`。

## 当前文档

- `docs/PRODUCT.md`：产品边界、核心概念、信息架构、功能规格和实现状态。
- `docs/CONFIRMATIONS.md`：设计确认单；`已定` / `待确认` / `待办` / `作废` 的真相源。
- `docs/DEVELOPMENT.md`：开发文档与里程碑划分。
- `AGENTS.md`：仓库事实、阶段 0 决策、编码与流程约定。
- `docs/design-prototype-v2/index.html`：当前交互原型，像素 / 布局真相源。
- `docs/design-prototype-v2/README.md`：原型 E2E 参考，覆盖点击点、预期结果、生产实现差异与截图。
- `docs/design-prototype-v2/shots/`：原型截图。

## 打开原型

直接用浏览器打开：

```text
docs/design-prototype-v2/index.html
```

也可以加 hash 直达场景，例如：

```text
#/chat
#/conversation
#/inbox
#/environments
#/resources
#/workbench
#/nodes
#/settings
#/login
#/setup
```

顶部原型栏可以切换场景和主题；`docs/design-prototype-v2/README.md` 记录每条完整操作路径。

## 重新实现

按 `docs/DEVELOPMENT.md` 的里程碑实现。规划时遵循：

- 底层到上层、核心到周边、通用到特用。
- 一次只规划一个里程碑。
- 只有方案审核需要人工确认；其余步骤自动推进。
- Rust 前端命令使用 `bun`；Rust 门禁通过 `mise exec --` 或 `mise run` 执行。
- Rust 与前端行覆盖率门槛都是 100%。

里程碑划分见 `docs/DEVELOPMENT.md`。
