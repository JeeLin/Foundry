# 设计语言与组件样式

> AgentFleet Web 的设计语言最小集。本文是可执行规范：`packages/web/src/styles/tokens.css`
> 是颜色/间距/字体的唯一前端真相源，`packages/web/src/styles/components.css` 是本文定义的
> 基础组件的唯一样式真相源。页面不得写死颜色、字号或间距数值。
>
> 适用范围：登录面板、设备列表。阶段 0 的 agent 页 / 会话列表 / 对话页沿用本文，
> 但具体复合组件在对应里程碑扩展。
>
> 本文所有 `文件:行号` 均在 v0.3.0 第 5 轮用 `grep -n` 对 HEAD `463b04f` 加当时工作树核实；
> token 与选择器清单由 `tokens.css` / `components.css` 逐行机械比对得出。
> 行号会随并行修改漂移，引用前一律重新 `grep -n`。

## 1. 原则

- **深色、等宽、高信息密度、键盘优先。**
- **双通道表意**：状态同时用文字与状态点表达，不能只靠颜色区分。
- **能力缺失就不显示**：产品做不到的控件不渲染，既不放灰按钮，也不弹「暂不支持」提示。
  「隐藏」与「禁用」是两回事，见第 6 节——**只有**请求正在进行、临时不可重复提交时，
  才允许把已有控件设为 `disabled`，且必须另有可见反馈（如「加载中…」文案），禁用态本身
  不能是唯一反馈。
- **不编造数据**：不写进度百分比、不做打字机效果、不做气泡/头像、不伪造时间。
- 用户看得懂的话优先于内部术语；错误写「发生了什么 + 下一步」，不用「操作失败」。
- 不用装饰性动画；`prefers-reduced-motion` 下不依赖动效也能完整理解界面
  （`components.css:276-283` 在 `prefers-reduced-motion: reduce` 下关闭全部 transition/animation）。

## 2. 颜色（`--af-*` token）

`tokens.css` 中实际定义的 10 个颜色 token（`tokens.css:3-12`）全表如下，没有其他颜色变量：

| 语义 | token | 色值 | 用途 |
|---|---|---|---|
| 页面底色 | `--af-bg` | `#11151b` | 全局背景；也用作输入框底色 |
| 卡片 / 表格底色 | `--af-surface` | `#171c24` | 面板、表格容器 |
| 悬浮底色 | `--af-surface-raised` | `#1d2530` | 输入 hover 底色、表格行 hover 底色 |
| 边框 | `--af-border` | `#303b49` | 面板、输入框、表格分隔线 |
| 主文本 | `--af-text` | `#e6edf3` | 标题、正文、输入值 |
| 次文本 | `--af-text-muted` | `#9aa8b8` | 表头、标签、辅助说明、空态、离线状态点 |
| 焦点强调 | `--af-accent` | `#64d8cb` | focus outline、按钮主色 |
| 焦点底色 | `--af-accent-soft` | `rgba(100, 216, 203, 0.12)` | 输入聚焦底色、按钮 hover 底色 |
| 危险 / 错误 | `--af-danger` | `#ff8a80` | 错误文字 |
| 成功 / 在线 | `--af-success` | `#7ee0a8` | 在线状态点 |

- 只有 `online` / `offline` 两种设备状态，因此没有任何 token 代表「警告 / 等待」。
  需要新语义色时先在 `tokens.css` 加 token，再回来改本表，不要在本表中预列。
- 文字与背景对比度不低于 4.5:1；状态点必须搭配中文文案，颜色仅是第二通道。

## 3. 字体与字号

- 字体族：`--af-font-mono`（`tokens.css:15`）：系统 monospace 栈（ui-monospace, SFMono-Regular,
  Menlo, Consolas, 'Liberation Mono', monospace）。中文回退到系统中文字体，不引入外部字体。
- 字号与行高在 token 中**成对**给出（`tokens.css:16-25`）：

| 字号 token | 行高 token | 字号 / 行高 | 用途 |
|---|---|---|---|
| `--af-font-xs` | `--af-line-xs` | 11px / 16px | 表头 |
| `--af-font-sm` | `--af-line-sm` | 12px / 18px | 标签、提示、错误、空态 |
| `--af-font-md` | `--af-line-md` | 13px / 20px | 正文、输入、按钮、表格 |
| `--af-font-lg` | `--af-line-lg` | 15px / 22px | 卡片标题 |
| `--af-font-xl` | `--af-line-xl` | 20px / 28px | 页面标题 |

- 字重只用到 `600`（`components.css:50` `.af-card__title`、`:136` `.af-button`、`:227` `.af-table th`）；
  其余文字沿用浏览器默认字重。不靠大写字母做层级。

## 4. 间距与布局

- 基准单位 4px，但 `tokens.css` **没有** `--af-space-1`。实际定义从 `--af-space-2` 起
  （`tokens.css:28-32`）：`--af-space-2`=8、`--af-space-3`=12、`--af-space-4`=16、
  `--af-space-5`=24、`--af-space-6`=32。最小间距是 8px，需要 4px 间隔时不要凭空引入新 token，
  优先改用更大的间距。
- 圆角 `--af-radius`=4px（`tokens.css:34`）；边框宽度 `--af-border-width`=1px（`tokens.css:35`）。
- 页面外壳 `.af-shell`（`components.css:22-28`）：`grid`、间距 `--af-space-5`、最大宽 `120ch`、
  内边距 `--af-space-6` / `--af-space-4`。登录态追加 `.af-shell--login`（`:30-33`）：垂直居中、
  撑满视口高度。
- 登录面板 `.af-card--login`（`components.css:42-44`）：单列、宽 `min(360px, 100%)`；
  标签在输入上方（`.af-label` `:88-94`），提交按钮紧随输入下方（`.af-field` 下外边距
  `--af-space-4`，`components.css:182-184`）。
- 设备页：操作区 `<header class="af-actions">`（`components.css:287-292`：`flex` + `flex-wrap` +
  `justify-content: flex-end` + `gap: --af-space-3`）在图与表**之上**，随后是单张卡片（`.af-card`
  `:35-40`）包裹的表格容器（`.af-table-wrap` `:201-206`，横向溢出时滚动），单元格
  `white-space: nowrap`（`components.css:216-221`）不压缩状态列。
- 信息密度优先：单元格上下内边距 `--af-space-2`（`components.css:218`），无卡片阴影、无渐变。

## 5. 状态与层级

设备状态只有两个值，来自 `/api/devices` 的 `status` 字段，使用「文字 + 状态点」双通道：

| 状态值 | 文案 | 状态点 | 实现位置 |
|---|---|---|---|
| `online` | 在线 | 实心圆 `●`，`--af-success` | `DeviceTable.vue:14`（文案）+ `components.css:266-269`（实心） |
| `offline` | 离线 | 空心 circle `○`，`--af-text-muted` | `DeviceTable.vue:15`（文案）+ `components.css:271-274`（空心） |

状态点由 `.af-status` 容器（`components.css:252-256`，`inline-flex` + `gap`）包住
`.af-status-dot`（`:258-264`，8px 圆点，`aria-hidden`）与相邻文字；状态类名是组合词
`.af-status--online` / `.af-status--offline`，不是 `is-*` 类。

后续扩展的 agent 三态、会话五态沿用同一规则：每个状态有固定中文字文案 + 固定形状，
颜色仅作冗余提示。加载、空态、错误态也使用明确文案，不只用图标：

- 加载中：`加载中…`（`DeviceTable.vue:58-63`，`.af-empty` 样式，`components.css:243-251`）
- 空态：`还没有设备接入，运行 afcli 接入`（`DeviceTable.vue:64-69`）
- 错误：`读取设备失败：{原因}`（`DeviceTable.vue:40-57` 的 `.af-error-block`；文案在
  `:48`，`role="alert"` 在 `:46`，`.af-error` 样式在 `components.css:186-191`；
  原因来自服务端或网络错误，不自行编造）——**同一块内紧随「重试」按钮**
  （`DeviceTable.vue:50-56`，`.af-button af-button--quiet` 在 `:51`，文案在 `:55`），
  点击只 `emit('retry')`（`:53`），由 `App.vue` 的 `@retry="loadDevices"`（`App.vue:169`）
  重新拉取，组件自身从不发请求（`DeviceTable.vue:24` 注释）。错误文案与重试按钮同排布局见
  `.af-error-block`（`components.css:194-199`：`flex` + `flex-wrap` + `align-items: center`）。

四者互斥渲染（错误 → 加载中 → 空态 → 表格），同一时刻只显示一条。

## 6. 键盘与焦点

- DOM 顺序即 Tab 顺序，组件不设 `tabindex`。登录页：认证方式 tab（`#af-login-tab`
  `LoginPanel.vue:87-97`、`#af-setup-tab` `:98-108`）→ 密码输入 `#af-password`
  （`:170-179`）→ 提交按钮（`:180-185`）。首次设置页同理：两个 tab → `#af-setup-token`
  （`:128-136`）→ `#af-setup-password`（`:143-151`）→ 提交（`:153-158`）。
- 设备页（登录成功后 `App.vue:135-177` 的 `v-else` 块取代登录面板，Tab 只落在可聚焦控件上）：
  **刷新**（`#af-refresh`，`App.vue:139-147`）→ **改密**（`#af-change-password`，`App.vue:148-155`）→
  **登出**（`#af-logout`，`App.vue:156-163`）。三者在 DOM 中同处
  `<header class="af-actions">`（`App.vue:138-164`）内，顺序与视觉分组一致；Tab 顺序始终以 DOM 为准。
- 改密表单 `PasswordForm` 展开后（`App.vue:171-176`，`v-if="openPasswordForm"`）追加在
  `header` 与 `DeviceTable` 之后：**当前密码** `#af-current-password`
  （`PasswordForm.vue:38-46`）→ **新密码** `#af-new-password`（`PasswordForm.vue:53-61`）→
  **保存新密码**（`type="submit"`，`PasswordForm.vue:63-68`）→ **取消**
  （`PasswordForm.vue:69-75`，不发请求，直接收起表单）。收起后焦点序列回到上面的三段。
- 焦点不自动跳转：改密按钮被点击后表单展开在新位置，焦点停在原按钮上，用户继续 Tab 前进。
- 焦点样式只有 `:focus-visible` 与 `is-focus` 两种写法，完全相同：2px 实线 `--af-accent`
  outline + 2px offset。输入额外把边框改成 `--af-accent`、底色改成 `--af-accent-soft`
  （`components.css:111-117`）；按钮只加 outline（`:145-149`）。禁止移除 outline 而无等价替代。
- 按钮与输入使用原生 `<button type="submit">` / `<input>`，键盘 Enter / Space 走浏览器默认行为；
  组件不劫持快捷键。
- hover 用 `:hover` 伪类表达，不用类：输入 `:hover:not(:disabled)` 换边框色与底色
  （`components.css:106-109`），按钮 `:hover` 换 `--af-accent-soft` 底色（`:141-143`），
  表格行 `tbody tr:hover` 换 `--af-surface-raised` 底色（`:230-232`）。
- active 用 `:active` 伪类（可被 `is-active` 类复现）：输入 `:active:not(:disabled)` 把边框改成
  accent（`:119-122`），按钮 `:active` 反色并 `translateY(1px)`（`:151-156`）。
- **隐藏 vs 禁用（唯一规则，第 1 节与本节同一条）**：
  - 能力不存在 → 控件不渲染。例：未登录时不渲染刷新 / 改密 / 登出与改密表单
    （`App.vue:135-177` 的 `v-else` 块）；
    当前实现**没有**任何灰按钮或「暂不支持」占位。
  - 刷新按钮是 `:disabled="loading"` 的**唯一**用例（`App.vue:143`），此时表格同时显示
    `加载中…`（`DeviceTable.vue:62`），禁用态不是唯一反馈。
  - 临时不可用（请求进行中）→ 可以用 `disabled` 阻止重复提交，但必须同时有可见反馈，
    禁用态不能是唯一反馈。`components.css:124-128` 给 `.af-input:disabled` /
    `.af-input.is-disabled` 降透明度到 0.55 并设 `cursor: not-allowed`；
    **按钮没有定义任何 `:disabled` 或 `is-disabled` 样式**，因此按钮禁用时必须另有文字反馈
    （如把按钮文案换成「提交中…」或显示加载文案），不能指望按钮自己变灰。
- `prefers-reduced-motion`：`components.css:276-283` 关闭全部过渡动画；当前组件本身也没有
  装饰性动画，关闭与否不影响可理解性。

## 7. 组件最小集

所有组件类名以 `af-` 前缀，样式定义在 `components.css`。**状态类不是通用约定**：下面逐条列出
`components.css` 中实际存在的 `is-*` 选择器，共 5 条，全部挂在 `.af-input` / `.af-button` 上：

| 选择器 | 文件:行号 | 实际效果 |
|---|---|---|
| `.af-input.is-focus` | `components.css:112` | 与 `.af-input:focus-visible` 同组（`:111-117`）：accent 边框 + accent-soft 底 + 2px outline |
| `.af-input.is-active` | `components.css:120` | 与 `.af-input:active:not(:disabled)` 同组（`:119-122`）：accent 边框 |
| `.af-input.is-disabled` | `components.css:125` | 与 `.af-input:disabled` 同组（`:124-128`）：`opacity: 0.55` + `cursor: not-allowed` |
| `.af-button.is-focus` | `components.css:146` | 与 `.af-button:focus-visible` 同组（`:145-149`）：2px outline + 2px offset |
| `.af-button.is-active` | `components.css:152` | 与 `.af-button:active` 同组（`:151-156`）：accent 反色 + `translateY(1px)` |

- `is-hover` 在全仓（`packages/web/src`）零命中，**不存在**；hover 一律由 `:hover` 后代/伪类规则表达。
- `.af-button.is-disabled` **不存在**；`.af-status-dot`、`.af-table`、`.af-card` 等也没有 `is-*` 状态类。
- 当前所有 `.vue` 组件都没有使用任何 `is-*` 类；这些类只为未来的静态样式/测试预留，改样式时以伪类为准。

组件结构：

| 组件 | 选择器 / 文件:行号 | 结构 | 交互状态 |
|---|---|---|---|
| 页面外壳 | `.af-shell` `:22-28`，`.af-shell--login` `:30-33` | `<main>` | 不交互 |
| 卡片 | `.af-card` `:35-40`，`.af-card--login` `:42-44` | 单边框容器 | 不参与 Tab |
| 卡片标题 | `.af-card__title` `:46-51` | `<h2>` | 不交互 |
| 页面标题 | `.af-page-title` `:81-86` | `<h1>` | 不交互 |
| 认证方式 tabs | `.af-tabs` `:53-57`，`.af-tab` `:59-67`，选中态 `.af-tab[aria-selected='true']` `:69-72` | 两个 `<button role="tab">` | accent 边框 + accent 文字表示选中；无单独 hover 规则 |
| 标签 | `.af-label` `:88-94` | 小号次文本，位于输入上方 | 不单独交互 |
| 输入 | `.af-input` `:96-105` | `<label>` + `<input>` | hover 换色、focus outline、active 边框、disabled 降透明 |
| 字段容器 | `.af-field` `:182-184` | 包一组标签 + 输入 | 不交互 |
| 提示 | `.af-hint` `:74-79` | 小号次文本 | 不交互 |
| 按钮 | `.af-button` `:130-140` | `<button>` + 文字 | hover 底色（`:141-143`）、focus outline（`:145-149`）、active 下压（`:151-156`）；无 disabled 样式 |
| 次要按钮 | `.af-button--quiet` `:160-164`，hover `:166-169`，focus-visible `:171-173`，active `:175-180` | 与 `.af-button` 叠加使用：`background: transparent`、边框取 `--af-border`、文字取 `--af-text-muted`；改密 / 登出 / 取消 / 设备页刷新 / 错误态「重试」全部用它 | 共用 `.af-button` 的盒子与 outline；hover 换 `--af-text-muted` 边框 + `--af-surface-raised` 底；focus-visible 把 outline 改成 `--af-text-muted`；active 文字提亮到 `--af-text` 并 `translateY(1px)`，**不**做反色 |
| 错误 | `.af-error` `:186-191` | `<p role="alert">`，`--af-danger` | 仅文字 |
| 错误区块 | `.af-error-block` `:194-199` | `flex` + `flex-wrap` + `align-items: center`，包住错误文字与「重试」按钮 | 不交互，只是布局容器 |
| 表格容器 | `.af-table-wrap` `:201-206` | 横向滚动 + 边框 | 不交互 |
| 表格 | `.af-table` `:208-214`，单元格 `:216-221`，表头 `:223-228` | `<table>` 语义，`<th scope="col">` | 行 hover 高亮（`:230-232`），行不当按钮 |
| 数字列 | `.af-table__id` / `.af-table__time` `:238-241` | `font-variant-numeric: tabular-nums`；只有这两个类，`fingerprint` **没有**自己的选择器 | 不交互 |
| 空态 | `.af-empty` `:243-251` | 居中次文本 | 仅文字 |
| 状态 | `.af-status` `:252-256`，`.af-status-dot` `:258-264`，`.af-status--online` `:266-269`，`.af-status--offline` `:271-274` | `aria-hidden` 圆点 + 相邻状态文字 | 随 `af-status--online/offline` 变化；不改变 Tab 顺序 |
| 操作区 | `.af-actions` `:287-292` | `<header>`，`display: flex` + `flex-wrap: wrap` + `justify-content: flex-end` + `gap: var(--af-space-3)`，包住刷新 / 改密 / 登出 | 不交互，只是布局容器 |

`LoginPanel`、`DeviceTable`、`PasswordForm` 与 `header.af-actions` 是上述最小集的组合，不引入额外视觉语言。
`.af-table__fingerprint` **不存在**：`grep -n 'fingerprint' packages/web/src/styles/components.css` 零命中，
设备表只有一个「设备 ID」列（`DeviceTable.vue:77-79` 表头、`:96-98` 单元格）。

## 8. 原型（结构示意）

```text
AgentFleet                                          ← h1.af-page-title

                            [刷新] [改密] [登出]    ← header.af-actions（右对齐）
┌──────────────────────────────────────────────────────────┐
│ 设备                                                     │
│ 设备 ID                 状态    最近心跳    首次接入     │
│ 3f2a…9c01（32 位）       ● 在线  2026-…Z     2026-…Z     │
│ 8b7d…41ae（32 位）       ○ 离线  —           2026-…Z     │
└──────────────────────────────────────────────────────────┘

读取失败时，同一张卡片里只显示错误块（替换表格）：
┌──────────────────────────────────────────────────────────┐
│ 设备                                                     │
│ 读取设备失败：{原因}                        [重试]       │
└──────────────────────────────────────────────────────────┘

点「改密」后，改密卡片追加在设备卡片之下：
┌──────────────────────────────────────────────────────────┐
│ 修改密码                                                 │
│ 当前密码 [••••••••]                                      │
│ 新密码   [••••••••]                                      │
│ [保存新密码] [取消]                                      │
│ （失败时在本卡片内 role="alert" 显示原因）               │
└──────────────────────────────────────────────────────────┘

登录（未登录时替换上面的整块，`main.af-shell--login` 垂直居中；
tab 标签「登录」选中时显示下面这张的输入与按钮）：
┌──────────────────────┐
│  登录 AgentFleet     │
│  [登录][首次设置]    │
│  密码                │
│  [••••••••••••]      │
│  [ 登录 ]            │
│  （错误时显示原因）  │
└──────────────────────┘

首次设置 tab 选中时，同一个卡片换成（注意 token 标签是英文 `Setup token`）：
┌──────────────────────┐
│ 首次设置 AgentFleet  │
│  [登录][首次设置]    │
│  Setup token         │
│  [________________]  │
│  新密码              │
│  [••••••••••••]      │
│  [ 首次设置 ]        │
│  （错误时显示原因）  │
└──────────────────────┘
```

- 只有**一个**设备 ID 列：`crates/identity/src/lib.rs:135-137` 的 `node_id()` 就是
  `fingerprint()`，两者恒等，分成两列只会重复显示同一个 32 位十六进制串。接口仍返回两个字段
  （`crates/hub/src/http.rs:161` 的 `DevicePayload`，`:163` 的 `fingerprint`），但前端只渲染 `node_id`。
- 登录卡片顶部是「登录 / 首次设置」两个 tab（`LoginPanel.vue:82-109` 是 `role="tablist"` 容器，
  两个 `role="tab"` 按钮分别在 `:87-97`「登录」与 `:98-108`「首次设置」），标题为
  `登录 AgentFleet` / `首次设置 AgentFleet`（`LoginPanel.vue:43` 的 `title`，渲染在 `:76-81`）。
  首次设置分支的 token 字段标签是英文 `Setup token`（`LoginPanel.vue:127`），密码标签为 `新密码`
  （`:142`）；登录分支的标签为 `密码`（`:169`）。
- 时间列原样显示服务端毫秒时间戳转成的 ISO 字符串，空心跳显示 `—`（`packages/web/src/api.ts:23-28`）。
- 设备页从 `App.vue:135-177` 的 `v-else` 块渲染，DOM 顺序为：
  `<header class="af-actions">`（`App.vue:138-164`）→ `DeviceTable` 卡片（`App.vue:165-170`）→
  改密表单 `PasswordForm`（`App.vue:171-176`）。
- **刷新 / 改密 / 登出三个按钮已经同处 `header.af-actions` 内**（`App.vue:139-147` 刷新、
  `:148-155` 改密、`:156-163` 登出），视觉上是一行右对齐的操作区，位于设备卡片**之上**；
  `App.vue:136-137` 的注释明确写了「Actions sit above the table so 表格 → 操作区 never interleaves」。
  三者统一 `class="af-button af-button--quiet"`（`App.vue:141` / `:150` / `:158`），
  样式见 `components.css:160-180`；`justify-content: flex-end` 在 `components.css:290`。
- 设备读取失败时，错误块显示 `读取设备失败：{原因}`（`DeviceTable.vue:48`）并在同一行给出
  「重试」按钮（`DeviceTable.vue:50-56`，文案在 `:55`），点击 `emit('retry')`（`:53`），
  由 `App.vue:169` 的 `@retry="loadDevices"` 重新拉取——组件自身不发请求。

## 9. 原型与实现差异

原型与本节以外的示意图曾经描述的下列要素，当前实现中**不存在**，实现以本节为准：

1. **没有独立的「指纹」列**：`node_id` 与 `fingerprint` 恒等（`crates/identity/src/lib.rs:135-137`），
   前端合并为单列「设备 ID」（`DeviceTable.vue:77-79`、`:96-98`），`fingerprint` 字段保留在类型里
   但不渲染（`DeviceTable.vue:6-7` 注释写明 "kept for payload fidelity, not rendered"）。接口
   `DevicePayload` 仍同时返回两个字段（`crates/hub/src/http.rs:161` 定义，`:163` 是 `fingerprint`，
  填值在 `:358-361`）。`components.css` 里**没有** `.af-table__fingerprint` 选择器。
2. **没有「警告 / 等待」色**：`--af-warning` 已从 `tokens.css` 删除，全仓 `packages/` 零命中。
3. **没有 `--af-space-1`（4px）**：间距 token 从 `--af-space-2`（8px）起。
4. **没有任何 `is-hover` 类**，也没有按钮的 `is-disabled` 样式。
5. **没有灰按钮**：能力缺失的控件直接不渲染。次要动作用 `.af-button--quiet`（与 `.af-button`
   叠加），`components.css:160-164` 定义 `background: transparent`、`border-color: var(--af-border)`、
   `color: var(--af-text-muted)`；hover / focus-visible / active 分别在 `:166-169` / `:171-173` /
   `:175-180`（active 只提亮文字并下压 1px，不反色）。共五处使用：刷新（`App.vue:141`）、
   改密（`App.vue:150`）、登出（`App.vue:158`）、取消（`PasswordForm.vue:70`）、
   错误态「重试」（`DeviceTable.vue:51`）。
6. **登出 / 改密入口已实现，不再是差异项**：设备页 `header.af-actions` 渲染 `#af-change-password`
   （`App.vue:148-155`）与 `#af-logout`（`App.vue:156-163`），分别调用 `packages/web/src/api.ts:119-120`
   的 `changePassword()` 与 `:104-105` 的 `logout()`；改密由 `PasswordForm.vue` 就地展开
   （`App.vue:171-176`），成功后收起，失败时在表单内 `role="alert"` 显示原因
   （`PasswordForm.vue:76-82`）。后端端点为 `POST /api/logout`、`POST /api/password`
   （`crates/hub/src/http.rs:180-181`）。旧版本本文曾写「没有登出 / 改密入口」，**已作废**。
7. **没有独立的行点击交互**：表格行只 hover 高亮，不可点击，也不能展开。
8. 时间列原样显示服务端毫秒时间戳转成的 ISO 字符串，空心跳显示 `—`（`packages/web/src/api.ts:23-28`），
   没有「刚刚 / 5 分钟前」这类相对时间。
9. **错误态「重试」按钮已实现，不再是差异项**：设备读取失败时错误块里同时有
   `读取设备失败：{原因}`（`DeviceTable.vue:48`）与「重试」按钮（`DeviceTable.vue:50-56`，
   文案 `:55`），按钮只 `emit('retry')`（`:53`），由 `App.vue:169` 的 `@retry="loadDevices"`
   重新拉取；`DeviceTable.vue:24` 注释明确组件自身从不发请求。`.af-error-block`
   （`components.css:194-199`）把两者排成一行并允许换行。

## 10. 状态

本文替代原占位文档，作为 v0.3.0 子任务 1 的交付物；第 5 轮修复后已与
`tokens.css` / `components.css` / `App.vue` / `LoginPanel.vue` / `DeviceTable.vue` /
`PasswordForm.vue` / `crates/identity/src/lib.rs` / `crates/hub/src/http.rs` 逐项对齐。
上一版本曾标注两项「尚未落地」（`.af-button--quiet` 规则、错误态「重试」按钮），
本版核实两者**均已落地**，相应「待核实 / 尚未实现」表述已删除。
后端接口或组件增删时，必须同步更新第 2、4、5、6、7、8、9 节的清单与行号。
