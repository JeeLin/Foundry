# 阶段 1 Web 页面结构

阶段 1 的项目、任务与执行能力仍由 `ProjectPage.vue`、`TaskBoard.vue` 与 `TaskDetail.vue` 承载；v0.11.2 起顶层信息架构改为对话 / 设备 / 项目三页，`App.vue` 是唯一数据拥有者，左栏（`PageShell.vue` 的 `.fd-siderail`）常驻项目列表、最近会话与底部「更多」。旧首页 `HomePage.vue`、假派活框与三列空看板已经删除，默认着陆页改为对话页；旧首页驱动的 `GET /api/home` 已随接口清理一并移除。

## 页面与数据流

| 页面 | 组件 | 读取 | 写入/动作 |
| --- | --- | --- | --- |
| 对话 | `App.vue` + `ConversationWorkspace.vue` | `GET /api/sessions`、`GET /api/sessions/{id}/events`、`GET /api/agents` | 新建/导入会话、发送、停止、释放和转为任务 |
| 设备 | `App.vue` + `DeviceTable.vue` + `JoinDevicePage.vue` | `GET /api/devices`、`GET /api/agents`、`GET /api/tokens` | 设备行内展开 agent、重扫、接入与卸载命令 |
| 项目 | `ProjectPage.vue` | `GET /api/projects`、`GET /api/projects/{id}/bindings` | 左栏直选进入六态看板；后续动作沿用任务接口 |
| 任务看板 | `TaskBoard.vue` | `GET /api/projects/{id}/tasks`、`GET /api/tasks/{id}/executions` | `POST .../tasks`、`POST .../assign`、`POST .../retry` |
| 任务详情 | `TaskDetail.vue` | 看板传入的任务与执行记录 | 无额外写入 |

`App.vue` 是唯一的数据拥有者：项目选择、任务选择、加载与错误状态都在 shell 层，页面组件只接收 props 并发出事件。对话页默认着陆，会话可用 `#/chat/<sessionId>` 深链接恢复，项目可用 `#/projects/<projectId>` 直达。派发与重试成功后会重新读取任务和执行记录；失败时直接显示 Hub 返回的 `error` 文本。

## 导航映射

项目只有三个顶层页面：`chat`、`devices`、`projects`。左栏底部「更多」汇集主题、刷新、资源库、修改密码和退出登录；资源库在设备页以折叠区呈现。快捷键 `g` 后接 `c` / `d` / `p`（`PAGE_SHORTCUTS`，序列窗口 1000ms）与 `?` 帮助由 `shortcuts.ts` 的状态机派生。旧 `home` / `settings` hash 仍可解析并回退到对话页，避免历史链接白屏。

## 项目与验收

- 新建项目只保留 `has_code: boolean` 开关，提示「代码区将在下一阶段提供」；旧三形态选择、字段与标签全部删除。
- 新建任务只填写标题、任务指令和单一「验收说明」（`done_when_description`）；不再出现「允许设备 / 允许 agent」、验收脚本、人工验收徽标或双 `done_when` 轨道。
- `Idle` 只用于 ACP 运行时态与设备更新态，不作为任务状态消费。

## 状态徽标

任务状态保留 hub 投影的六值词表，但看板按五列展示：`pending`/`queued` 合并为「待办」，`running` 为「在跑」，`review` 为「待验收」，`failed` 为「失败」，`done` 为「已完成（折叠）」。

| 值 | 徽标 |
| --- | --- |
| `pending` | 待派发 |
| `queued` | 已排队 |
| `running` | 执行中 |
| `review` | 待验收 |
| `done` | 已完成 |
| `failed` | 失败 |

失败任务在卡片和详情里显示 `failure_reason`；任务详情只显示一条验收说明和执行记录，不编造进度百分比。

## 三主题检查清单

新页面只使用 `--fd-*` 语义 token，没有内联颜色或主题分支。三个主题（`dark`、`light`、`eye`）必须逐项满足：

- [x] 左栏「直接对话」、三页导航可读，当前页有明确高亮。
- [x] 表单输入、按钮、选中态和键盘焦点在三种主题下都有可见边界。
- [x] 五列看板、状态徽标、失败原因在三种主题下对比度足够，没有溢出。
- [x] 任务详情的单一验收说明、执行记录与错误提示在三种主题下可读。
- [x] 小屏（≤72ch）下左栏、设备页与资源库入口仍须可达；2026-12-12 的窄屏 siderail 竖排处置保留：导航标签使用 `flex: none` + `white-space: nowrap`，避免标签被压成单字宽。

## 浏览器实看（v0.10.0 子任务 10，2026-12-10；2026-12-12 补拍）

真实浏览器（Chromium，临时 Hub + Vite dev，1600x960）逐页走过：项目看板、项目列表、设置页、登录页、任务详情右侧抽屉，三主题各至少三页共 11 张截图与逐页三行结论存`.mdflow/milestones/v0.10.0-reports/browser/`（gitignored，不进 git）。实看确认（当时的顶栏布局已随左栏改版替换，见 `PageShell.vue` 现行 `.fd-siderail`）：归档两段确认、已归档区还原按钮、详情右侧抽屉、细滚动条均成立。2026-12-12 补拍登录态四类页面（`dark-home.png` 历史首页截图、`dark-agent.png` 历史设置页 agent 分区、`dark-library.png` 资源库分区含环境档面板、`narrow-settings.png`/`narrow-home.png` 560px 窄屏），逐张回读确认渲染正常；`scripts/e2e-v010.sh` 在无 `DEEPSEEK_API_KEY` 时仍只报未执行，不记通过。

实看发现并修复一处真实缺陷：任务卡/详情误用不存在的 `var(--fd-body, #e2e4e7)`（暗色写死近白色），在 light 主题下文字近乎不可见；已改为三主题均有定义的 `--fd-text-body`。点卡片本体不打开详情（须点「详情」按钮）属既有设计，未改。小屏清单最后一项已于 2026-12-12 以 560px 窄视口实拍验证并勾选（见上），窄屏 siderail 竖排缺陷同轮修复。

## 已知边界

阶段 1 最小闭环不做筛选、搜索、批量操作，也不展示进度百分比。Hub 的 storage 层仍是唯一持久化真相；前端只在成功响应后更新本地列表，不乐观伪造状态。
