# 阶段 1 Web 页面结构

阶段 1 把「项目 → 任务 → 执行」变成可见的最小闭环：左侧导航的项目区有 `项目` 与 `任务看板` 两个真实页面，不再显示占位文字；顶栏阶段标签统一来自 `STAGE_LABEL`（`阶段 1 · 项目与任务`），避免组件内散落旧阶段字符串。

## 页面与数据流

| 页面 | 组件 | 读取 | 写入/动作 |
| --- | --- | --- | --- |
| 项目 | `ProjectPage.vue` | `GET /api/projects`、`GET /api/projects/{id}/bindings` | `POST /api/projects`，然后进入任务看板 |
| 任务看板 | `TaskBoard.vue` | `GET /api/projects/{id}/tasks`、`GET /api/tasks/{id}/executions` | `POST .../tasks`、`POST .../assign`、`POST .../retry` |
| 任务详情 | `TaskDetail.vue` | 看板传入的任务与执行记录 | 无额外写入 |

`App.vue` 是唯一的数据拥有者：项目选择、任务选择、加载与错误状态都在 shell 层，页面组件只接收 props 并发出事件。派发与重试成功后会重新读取任务和执行记录，让看板立刻反映 Hub 的真实状态；失败时直接显示 Hub 返回的 `error` 文本，409 原因不会被 `HTTP 409` 覆盖。

## 导航映射

| 页面键 | 侧栏分组 | 快捷键 | 标签 |
| --- | --- | --- | --- |
| `project` | projects | `g p` | 项目 |
| `task` | projects | `g t` | 任务看板 |
| `conversation` | scenes | `g c` | 对话 |
| `agent` | scenes | `g a` | agent |
| `device` | devices | `g d` | 设备 |
| `join` | devices | `g j` | 接入设备 |

`PAGE_KEYS` 是顺序真相源，`PageShell.vue` 的 `Record<PageKey, NavConfig>` 保证新增键必须同时配置导航；导航分组与快捷键都从这张表派生。

## 状态徽标

任务和执行的六种状态共用同一组中文标签，取自 `stage1-state.ts`（与 protocol 的字符串逐字对齐）：

| 值 | 徽标 |
| --- | --- |
| `pending` | 待派发 |
| `queued` | 已排队 |
| `running` | 执行中 |
| `review` | 待验收 |
| `done` | 已完成 |
| `failed` | 失败 |

失败任务在卡片和详情里显示 `failure_reason`；只有「完成口径」而没有验收脚本的任务才显示 `需人工验收`。两条 `done_when` 轨道在详情中分开展示，验收脚本为空时显示 `—`，不伪造默认值。

## 三主题检查清单

新页面只使用 `--fd-*` 语义 token，没有内联颜色或主题分支。三个主题（`dark`、`light`、`eye`）必须逐项满足：

- [ ] 顶栏阶段标签、侧栏项目/任务导航可读，当前页有明确高亮。
- [ ] 表单输入、按钮、选中态和键盘焦点在三种主题下都有可见边界。
- [ ] 六列看板、状态徽标、失败原因和人工验收标记对比度足够，没有溢出。
- [ ] 任务详情的双 `done_when`、执行记录与错误提示在三种主题下可读。
- [ ] `theme.test.ts` 的 `it.each(THEMES)` 覆盖会话、设备、agent、接入、项目与任务六个页面；页面级组件测试也逐主题渲染。

## 已知边界

阶段 1 最小闭环不做筛选、搜索、批量操作，也不展示进度百分比。Hub 的 storage 层仍是唯一持久化真相；前端只在成功响应后更新本地列表，不乐观伪造状态。
