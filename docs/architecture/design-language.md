# 设计语言与组件样式

> AgentFleet Web 的设计语言最小集。本文是可执行规范：`packages/web/src/styles/tokens.css`
> 是颜色/间距/字体的唯一前端真相源，`packages/web/src/styles/components.css` 是本文定义的
> 基础组件的唯一样式真相源。页面不得写死颜色、字号或间距数值。
>
> 适用范围：登录面板、设备列表。阶段 0 的 agent 页 / 会话列表 / 对话页沿用本文，
> 但具体复合组件在对应里程碑扩展。
>
> 本文所有 `文件:行号` 均在 v0.3.0 第 4 轮修复时用 `grep -n` 对 HEAD `443c533` 核实；
> token 与选择器清单由 `tokens.css` / `components.css` 逐行机械比对得出。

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
  （`components.css:244-251` 在 `prefers-reduced-motion: reduce` 下关闭全部 transition/animation）。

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

- 字重只用到 `600`（`components.css:50` `.af-card__title`、`:136` `.af-button`、`:195` `.af-table th`）；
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
  `--af-space-4`，`components.css:158-160`）。
- 设备列表：页面标题 + 单张卡片（`.af-card` `:35-40`）包裹的表格容器（`.af-table-wrap`
  `:169-174`，横向溢出时滚动），表格 `white-space: nowrap`（`:184-189`）不压缩状态列。
- 信息密度优先：单元格上下内边距 `--af-space-2`（`components.css:186`），无卡片阴影、无渐变。

## 5. 状态与层级

设备状态只有两个值，来自 `/api/devices` 的 `status` 字段，使用「文字 + 状态点」双通道：

| 状态值 | 文案 | 状态点 | 实现位置 |
|---|---|---|---|
| `online` | 在线 | 实心圆 `●`，`--af-success` | `DeviceTable.vue:14`（文案）+ `components.css:234-237`（实心） |
| `offline` | 离线 | 空心 circle `○`，`--af-text-muted` | `DeviceTable.vue:15`（文案）+ `components.css:239-242`（空心） |

状态点由 `.af-status` 容器（`components.css:220-224`，`inline-flex` + `gap`）包住
`.af-status-dot`（`:226-232`，8px 圆点，`aria-hidden`）与相邻文字；状态类名是组合词
`.af-status--online` / `.af-status--offline`，不是 `is-*` 类。

后续扩展的 agent 三态、会话五态沿用同一规则：每个状态有固定中文字文案 + 固定形状，
颜色仅作冗余提示。加载、空态、错误态也使用明确文案，不只用图标：

- 加载中：`加载中…`（`DeviceTable.vue:44-48`，`.af-empty` 样式，`:211-218`）
- 空态：`还没有设备接入，运行 afcli 接入`（`DeviceTable.vue:50-54`）
- 错误：`读取设备失败：{原因}`（`DeviceTable.vue:36-41`，`.af-error` 样式，`:162-167`；
  原因来自服务端或网络错误，不自行编造）

三者互斥渲染（错误 → 加载中 → 空态 → 表格），同一时刻只显示一条。

## 6. 键盘与焦点

- DOM 顺序即 Tab 顺序。登录页：认证方式 tab（登录 / 首次设置）→ 密码相关输入 → 提交按钮；
  设备页：登录成功后设备表替换登录面板并从页面标题开始浏览。
- 焦点样式只有 `:focus-visible` 与 `is-focus` 两种写法，完全相同：2px 实线 `--af-accent`
  outline + 2px offset。输入额外把边框改成 `--af-accent`、底色改成 `--af-accent-soft`
  （`components.css:111-117`）；按钮只加 outline（`:145-149`）。禁止移除 outline 而无等价替代。
- 按钮与输入使用原生 `<button type="submit">` / `<input>`，键盘 Enter / Space 走浏览器默认行为；
  组件不劫持快捷键。
- hover 用 `:hover` 伪类表达，不用类：输入 `:hover:not(:disabled)` 换边框色与底色
  （`components.css:106-109`），按钮 `:hover` 换 `--af-accent-soft` 底色（`:141-143`），
  表格行 `tbody tr:hover` 换 `--af-surface-raised` 底色（`:198-200`）。
- active 用 `:active` 伪类（可被 `is-active` 类复现）：输入 `:active:not(:disabled)` 把边框改成
  accent（`:119-122`），按钮 `:active` 反色并 `translateY(1px)`（`:151-156`）。
- **隐藏 vs 禁用（唯一规则，第 1 节与本节同一条）**：
  - 能力不存在 → 控件不渲染。例：未登录时不渲染刷新按钮（`App.vue:75-88` 的 `v-else` 块）；
    当前实现**没有**任何灰按钮或「暂不支持」占位。
  - 临时不可用（请求进行中）→ 可以用 `disabled` 阻止重复提交，但必须同时有可见反馈，
    禁用态不能是唯一反馈。`components.css:124-128` 给 `.af-input:disabled` /
    `.af-input.is-disabled` 降透明度到 0.55 并设 `cursor: not-allowed`；
    **按钮没有定义任何 `:disabled` 或 `is-disabled` 样式**，因此按钮禁用时必须另有文字反馈
    （如把按钮文案换成「提交中…」或显示加载文案），不能指望按钮自己变灰。
- `prefers-reduced-motion`：`components.css:244-251` 关闭全部过渡动画；当前组件本身也没有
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
| 页面外壳 | `.af-shell` `:22`，`.af-shell--login` `:30` | `<main>` | 不交互 |
| 卡片 | `.af-card` `:35`，`.af-card--login` `:42` | 单边框容器 | 不参与 Tab |
| 卡片标题 | `.af-card__title` `:46` | `<h2>` | 不交互 |
| 页面标题 | `.af-page-title` `:81` | `<h1>` | 不交互 |
| 认证方式 tabs | `.af-tabs` `:53`，`.af-tab` `:59`，选中态 `.af-tab[aria-selected='true']` `:69` | 两个 `<button role="tab">` | accent 边框 + accent 文字表示选中；无单独 hover 规则 |
| 标签 | `.af-label` `:88` | 小号次文本，位于输入上方 | 不单独交互 |
| 输入 | `.af-input` `:96` | `<label>` + `<input>` | hover 换色、focus outline、active 边框、disabled 降透明 |
| 字段容器 | `.af-field` `:158` | 包一组标签 + 输入 | 不交互 |
| 提示 | `.af-hint` `:74` | 小号次文本 | 不交互 |
| 按钮 | `.af-button` `:130` | `<button type="submit">` + 文字 | hover 底色、focus outline、active 下压；无 disabled 样式 |
| 错误 | `.af-error` `:162` | `<p role="alert">`，`--af-danger` | 仅文字 |
| 表格容器 | `.af-table-wrap` `:169` | 横向滚动 + 边框 | 不交互 |
| 表格 | `.af-table` `:176`，单元格 `:184`，表头 `:191` | `<table>` 语义，`<th scope="col">` | 行 hover 高亮（`:198`），行不当按钮 |
| 数字列 | `.af-table__id` / `.af-table__fingerprint` / `.af-table__time` `:206-209` | `font-variant-numeric: tabular-nums` | 不交互 |
| 空态 | `.af-empty` `:211` | 居中次文本 | 仅文字 |
| 状态 | `.af-status` `:220`，`.af-status-dot` `:226` | `aria-hidden` 圆点 + 相邻状态文字 | 随 `af-status--online/offline` 变化；不改变 Tab 顺序 |

`LoginPanel` 与 `DeviceTable` 是上述最小集的组合，不引入额外视觉语言。

## 8. 原型（结构示意）

```text
登录：                        设备列表：
┌──────────────────────┐      AgentFleet
│  登录 AgentFleet     │      ┌────────────────────────────────────────────┐
│  [登录][首次设置]    │      │ 设备 ID            状态  最近心跳  首次接入 │
│  密码                │      │ 3f2a…9c01（32 位）  ●在线  刚刚      …     │
│  [••••••••••••]      │      │ 8b7d…41ae（32 位）  ○离线  —         …     │
│  [ 登录 ]            │      └────────────────────────────────────────────┘
│  （错误时显示原因）  │
└──────────────────────┘
```

- 只有**一个**设备 ID 列：`crates/identity/src/lib.rs:135-137` 的 `node_id()` 就是
  `fingerprint()`，两者恒等，分成两列只会重复显示同一个 32 位十六进制串。
- 登录卡片顶部是「登录 / 首次设置」两个 tab（`LoginPanel.vue:52-76`），原标题设计图未画出。

## 9. 原型与实现差异

原型与本节以外的示意图曾经描述的下列要素，当前实现中**不存在**，实现以本节为准：

1. **没有独立的「指纹」列**：`node_id` 与 `fingerprint` 恒等（`identity/src/lib.rs:135-137`），
   前端合并为单列「设备 ID」。接口 `DevicePayload` 仍同时返回两个字段（`crates/hub/src/http.rs:326-334`）。
2. **没有「警告 / 等待」色**：`--af-warning` 已从 `tokens.css` 删除，全仓 `packages/` 零命中。
3. **没有 `--af-space-1`（4px）**：间距 token 从 `--af-space-2`（8px）起。
4. **没有任何 `is-hover` 类**，也没有按钮的 `is-disabled` 样式。
5. **没有灰按钮**：能力缺失的控件直接不渲染；当前页面里唯一的次要按钮（刷新，`App.vue:81-87`）
   也没有定义 `.af-button--quiet` 样式，视觉与普通按钮相同。
6. **没有登出 / 改密入口**：Hub 已有 `/api/logout`、`/api/password`（`crates/hub/src/http.rs:175-176`），
   但这属于后续里程碑补齐的 Web 入口，本文不承诺已有。
7. **没有独立的行点击交互**：表格行只 hover 高亮，不可点击，也不能展开。
8. 时间列原样显示服务端毫秒时间戳转成的 ISO 字符串，空心跳显示 `—`（`packages/web/src/api.ts:21-26`），
   没有「刚刚 / 5 分钟前」这类相对时间。

## 10. 状态

本文替代原占位文档，作为 v0.3.0 子任务 1 的交付物；第 4 轮修复后已与
`tokens.css` / `components.css` / `LoginPanel.vue` / `DeviceTable.vue` / `crates/hub/src/http.rs`
逐项对齐。后端接口或组件增删时，必须同步更新第 2、4、5、6、7 节的清单与行号。
