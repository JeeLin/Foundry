# 阶段 1 Web 页面结构

阶段 1 把「项目 → 任务 → 执行」变成可见的最小闭环：首页是项目工作台，项目页保留选择器与五列任务看板，左栏（`PageShell.vue` 的 `.fd-siderail`）提供底部「直接对话」入口与搜索（⌘K）、帮助（?）。顶层页面固定为 `home` / `project` / `settings`，由 `page-key.ts` 的 `PAGE_KEYS`、`PAGE_LABELS` 与 `PAGE_SHORTCUTS` 定义；键序状态机在 `shortcuts.ts`，组件内不散落旧阶段字符串。

## 页面与数据流

| 页面 | 组件 | 读取 | 写入/动作 |
| --- | --- | --- | --- |
| 首页 | `HomePage.vue` | `GET /api/home`、`GET /api/projects` | composer 提交直接进对话或建任务、点卡片打开项目看板 |
| 项目 | `ProjectPage.vue` | `GET /api/projects`、`GET /api/projects/{id}/bindings` | `POST /api/projects`（`name` + `has_code`），然后进入任务看板 |
| 任务看板 | `TaskBoard.vue` | `GET /api/projects/{id}/tasks`、`GET /api/tasks/{id}/executions` | `POST .../tasks`、`POST .../assign`、`POST .../retry` |
| 任务详情 | `TaskDetail.vue` | 看板传入的任务与执行记录 | 无额外写入 |

`App.vue` 是唯一的数据拥有者：项目选择、任务选择、加载与错误状态都在 shell 层，页面组件只接收 props 并发出事件。首页（`HomePage.vue`）读 `GET /api/home` 并渲染 composer 输入框（项目下拉含未归入项目 / 草稿两种去向）+ pending / running / review 三栏 + 最近对话折叠区，不渲染项目表。派发与重试成功后会重新读取任务和执行记录；失败时直接显示 Hub 返回的 `error` 文本。

## 导航映射

项目只有三个顶层页面：`home`、`project`、`settings`。左栏底部「直接对话」进入会话页，会话页提供新建与导入入口；设备、agent、接入与资源库都在设置页。快捷键 `g` 后接 `h` / `p` / `s`（`PAGE_SHORTCUTS`，序列窗口 1000ms）与 `?` 帮助由 `shortcuts.ts` 的状态机派生。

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
- [x] 小屏（≤72ch）下设置页分区导航换行可达（`settings.css` 的 `.fd-settings__nav` 已改为 flex-wrap），2026-12-12 以 560px 视口实拍复核（`narrow-settings.png`）：分区标签「设备 / agent / 资源库」横排可达；同轮发现并修复顶部 siderail 转横条时导航标签逐字竖排（`.fd-siderail__nav-label` 的 `flex: 1` 在窄宽下被压成单字宽），已改为 `flex: none` + `white-space: nowrap` 并复拍确认（`narrow-home.png`）。

## 浏览器实看（v0.10.0 子任务 10，2026-12-10；2026-12-12 补拍）

真实浏览器（Chromium，临时 Hub + Vite dev，1600x960）逐页走过：项目看板、项目列表、设置页、登录页、任务详情右侧抽屉，三主题各至少三页共 11 张截图与逐页三行结论存`.mdflow/milestones/v0.10.0-reports/browser/`（gitignored，不进 git）。实看确认（当时的顶栏布局已随左栏改版替换，见 `PageShell.vue` 现行 `.fd-siderail`）：归档两段确认、已归档区还原按钮、详情右侧抽屉、细滚动条均成立。2026-12-12 补拍登录态四类页面（`dark-home.png` 首页、`dark-agent.png` 设置页 agent 分区、`dark-library.png` 资源库分区含环境档面板、`narrow-settings.png`/`narrow-home.png` 560px 窄屏），逐张回读确认渲染正常；`scripts/e2e-v010.sh` 在无 `DEEPSEEK_API_KEY` 时仍只报未执行，不记通过。

实看发现并修复一处真实缺陷：任务卡/详情误用不存在的 `var(--fd-body, #e2e4e7)`（暗色写死近白色），在 light 主题下文字近乎不可见；已改为三主题均有定义的 `--fd-text-body`。点卡片本体不打开详情（须点「详情」按钮）属既有设计，未改。小屏清单最后一项已于 2026-12-12 以 560px 窄视口实拍验证并勾选（见上），窄屏 siderail 竖排缺陷同轮修复。

## 已知边界

阶段 1 最小闭环不做筛选、搜索、批量操作，也不展示进度百分比。Hub 的 storage 层仍是唯一持久化真相；前端只在成功响应后更新本地列表，不乐观伪造状态。
