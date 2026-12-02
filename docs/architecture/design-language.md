# 设计语言与组件样式

> Foundry Web 的设计语言（**v2 全量集**，v0.6.0 起）。本文是可执行规范：
> `packages/web/src/styles/tokens.css` 是颜色 / 字体 / 间距 / 圆角 / 动效的唯一前端真相源，
> `packages/web/src/styles/components.css` 是本文定义的基础组件的唯一样式真相源。
> 页面不得写死颜色、字号或间距数值。
>
> 适用范围：登录与首次设置、设备概览、agent 详情、接入设备、对话工作区。
> 三套主题（黑暗 / 护眼 / 明亮）都必须满足本文的全部要求。
>
> **引用约定**：本文一律用「文件 + 符号 / 选择器 / 文案」定位源码，不写 `文件:行号`。
> 行号会随无关编辑漂移，符号与选择器不会。若某处确实无法用符号定位（例如一段模板结构），
> 就描述可 `grep` 的字面量（id、class、文案）。禁止把行号当作永久基线。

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
  （`components.css` 的 `@media (prefers-reduced-motion: reduce)` 关闭全部 transition/animation）。

## 2. 颜色（`--fd-*` token）

颜色 token 全部定义在 `packages/web/src/styles/tokens.css`，按「深色为 `:root` 默认、
另两套主题覆盖同名变量」组织。组件只引用 token，不写色值。

**基础色板（`:root`，即黑暗主题）**

| 语义 | token | 色值 | 用途 |
|---|---|---|---|
| 页面底色 | `--fd-bg` | `#08090a` | 全局背景；主工作台底色 |
| 下沉底色 | `--fd-bg-sunken` | `#050506` | 侧栏、引导区等「凹进去」的区域 |
| 卡片 / 表格底色 | `--fd-surface` | `#101112` | 面板、表格容器 |
| 悬浮底色 | `--fd-surface-raised` | `#16181a` | 输入 hover、表格行 hover、当前导航项、弹出层 |
| 边框 | `--fd-border` | `#23262a` | 面板、输入框、表格分隔线 |
| 强边框 | `--fd-border-strong` | `#34383d` | 引导区虚线框 |
| 主文本 | `--fd-text` | `#f7f8f8` | 标题、正文、输入值 |
| 正文 | `--fd-text-body` | `#e2e4e7` | 段落正文 |
| 次文本 | `--fd-text-muted` | `#8a8f98` | 表头、标签、辅助说明 |
| 弱文本 | `--fd-text-faint` | `#62666d` | 侧栏分组标题、空态提示 |
| 强调 | `--fd-accent` | `#6ee7d0` | 主按钮、focus、当前项、品牌标记 |
| 强调底色 | `--fd-accent-soft` | `rgba(110, 231, 208, 0.12)` | 输入聚焦底色、按钮 hover 底色 |
| 危险 / 错误 | `--fd-danger` | `#ff7b72` | 错误文字、失败状态 |
| 成功 / 在线 | `--fd-success` | `#56d364` | 在线状态点、成功文案 |
| 焦点环 | `--fd-focus-ring` | `rgba(110, 231, 208, 0.6)` | `outline` 颜色，统一焦点可见性 |
| 遮罩 | `--fd-overlay` | `rgba(3, 4, 5, 0.72)` | 模态层背景 |
| 浮起阴影 | `--fd-shadow-raised` | `0 1px 0 rgba(255,255,255,0.03), 0 12px 32px rgba(0,0,0,0.48)` | 弹出层、悬浮卡片 |

色值取自 Linear 实测（页面 `#08090a`、面板 `#101112`），刻意做成「近黑、几乎中性」：
bg / surface / raised 之间只差一到两个亮度点，靠分层而非重边框区分卡片。

**主题覆盖**：`:root[data-theme='eye']`（护眼，暖灰低蓝光）与 `:root[data-theme='light']`
（明亮，纸白）各覆盖上表全部颜色 token，**变量名完全一致**。组件不得判断当前主题，
也不得写 `[data-theme=...]` 选择器。三套主题的取值只在 `tokens.css` 出现。

- 文字与背景对比度不低于 4.5:1；状态点必须搭配中文文案，颜色仅是第二通道。
- 需要新语义色时先在 `tokens.css` 加 token，再回来改本表，不要在本表中预列。
- 三主题的验收要求：每个页面在黑暗 / 护眼 / 明亮下都必须可读，不能只验默认主题。
- **默认固定深色，不跟随系统**：`resolveTheme(stored)` 只认 `localStorage` 的
  `fd-theme`（`dark` / `light` / `eye`），未存或非法值一律回落到 `dark`；
  用户在顶栏的三个 `aria-pressed` 分段按钮切换并写回。`initTheme` 在挂载前
  写 `document.documentElement.dataset.theme`，避免首帧闪色。深色是产品基调，
  系统浅色偏好不能决定首屏（用户裁定，2026-12-02）。

## 3. 字体与字号

- 字体族：`--fd-font-mono`：系统 monospace 栈（ui-monospace, SFMono-Regular,
  Menlo, Consolas, 'Liberation Mono', monospace）。中文回退到系统中文字体，不引入外部字体。
- 字号与行高在 token 中**成对**给出：

| 字号 token | 行高 token | 字号 / 行高 | 用途 |
|---|---|---|---|
| `--fd-font-xs` | `--fd-line-xs` | 11px / 16px | 表头 |
| `--fd-font-sm` | `--fd-line-sm` | 12px / 18px | 标签、提示、错误、空态 |
| `--fd-font-md` | `--fd-line-md` | 13px / 20px | 正文、输入、按钮、表格 |
| `--fd-font-lg` | `--fd-line-lg` | 15px / 22px | 卡片标题 |
| `--fd-font-xl` | `--fd-line-xl` | 20px / 28px | 页面标题 |
| `--fd-font-2xl` | `--fd-line-2xl` | 26px / 34px | 登录页 / 空态大标题 |

- 字重只用到 `--fd-font-weight-strong`（`600`，`.fd-card__title`、`.fd-page-title`、`.fd-button`、`.fd-table th`、`.fd-page__title`、`.fd-empty__title`）；
  其余文字沿用浏览器默认字重。不靠大写字母做层级。

## 4. 间距与布局

- 基准单位 4px，`tokens.css` 定义 `--fd-space-1`=4、`--fd-space-2`=8、`--fd-space-3`=12、
  `--fd-space-4`=16、`--fd-space-5`=24、`--fd-space-6`=32、`--fd-space-7`=48。
  `--fd-space-1` 只用于图标与文字、状态点与文字这类「同一行内的紧贴间距」；
  块与块之间仍从 `--fd-space-3` 起，保持信息密度的层次。
- 圆角：`--fd-radius-sm`=3px（标签、状态点外框）、`--fd-radius`=6px（默认）、
  `--fd-radius-lg`=10px（弹层、大卡片）。边框宽度 `--fd-border-width`=1px。
- 布局宽度：`--fd-sidebar-width`=224px、`--fd-sidebar-width-collapsed`=56px。
- 动效：`--fd-duration-fast`=120ms、`--fd-duration-base`=180ms、`--fd-ease`；
  `prefers-reduced-motion: reduce` 下两个时长归零，不依赖动效也能完整理解界面。
- 页面外壳 `.fd-shell`：登录后是**满宽 app frame**——`grid`、无内边距、无最大宽，
  把视口高度整块交给 `.fd-workspace`（`grid-template-rows: auto minmax(0, 1fr)`、
  `height: 100vh`），顶栏贴顶、主区自己滚动。**不要**给已登录态重新加 `max-width`
  或 `place-content: center`：那会把工作台压成一条居中的窄栏，顶部留出死白带。
  登录态追加 `.fd-shell--login`：`justify-self: center`、最大宽 `120ch`、
  `padding-top: --fd-space-6`，**只水平居中、不垂直居中**。
- 登录后的工作区 `.fd-workspace` 由顶栏、左侧 `nav.fd-sidenav` 与主区
  `section.fd-workspace__main` 组成：顶栏放品牌、阶段文案与全局动作；
  左侧导航按场景分三段：项目（阶段 1 接入前的占位）、对话与 agent、设备与接入；主区一次只显示一个场景页。
  顶栏品牌标记 `BrandMark.vue` 是「agent 代工厂」的图解：一个派工口 → 分派节点 →
  三个并行生产单元，对应「一个 Hub 派活给多台设备」。它是纯几何 SVG（`aria-hidden`），
  同时用于登录卡片与 `public/favicon.svg`；不在组件里写色值，统一取 `--fd-accent`。
  窄屏下导航转为横向，仍保持同样顺序。
- 登录面板 `.fd-card--login`：单列、宽 `min(380px, 100%)`；
  标签在输入上方（`.fd-label`），提交按钮紧随输入下方（`.fd-field` 下外边距
  `--fd-space-4`）。
- 设备页：页面标题之下是设备表；操作区 `.fd-topbar .fd-actions` 在顶栏内（不在页面内），
  表格容器 `.fd-table-wrap` 横向溢出时滚动，单元格 `white-space: nowrap`
  不压缩状态列。设备页左侧强调色用 `--fd-success`，表达「现场清单」。
- agent 页：`.fd-page--agents` 左侧强调色用 `--fd-danger`，先呈现三态诊断
  （没找到 / 起不来 / 能用），再展示能力与原因。这一页列的是 **Hub 全量 agent**，
  故表格首列固定为「归属设备」（`agent.node_id`）：没有这一列，跨设备列表分不清
  某个 agent 装在哪台机器上。设备页里同名的 `agent` 列给出 `<N> 个 · 可用 <R>`
  摘要，用户不必展开面板就能判断该设备有没有可用 agent；无 agent 时渲染 `—`。
- 会话 / 轨迹骨架页：`.fd-page--placeholder` 左侧强调色用 `--fd-accent`，
  只确认入口与文案，不伪造会话数据或事件流。
- 信息密度优先：单元格上下内边距 `--fd-space-2`，无卡片阴影、无渐变。

## 5. 状态与层级

设备状态只有两个值，来自 `/api/devices` 的 `status` 字段，使用「文字 + 状态点」双通道：

| 状态值 | 文案 | 状态点 | 实现位置 |
|---|---|---|---|
| `online` | 在线 | 实心圆 `●`，`--fd-success` | `DeviceTable.vue` 的 `DEVICE_STATUS_ONLINE` 文案 + `.fd-status--online .fd-status-dot` |
| `offline` | 离线 | 空心 circle `○`，`--fd-text-muted` | `DeviceTable.vue` 的 `DEVICE_STATUS_OFFLINE` 文案 + `.fd-status--offline .fd-status-dot` |

状态点由 `.fd-status` 容器（`inline-flex` + `gap`）包住
`.fd-status-dot`（8px 圆点，`aria-hidden`）与相邻文字；状态类名是组合词
`.fd-status--online` / `.fd-status--offline`，不是 `is-*` 类。

agent 面板与后续会话五态沿用同一规则：每个状态有固定中文文案 + 固定形状，
颜色仅作冗余提示。加载、空态、错误态也使用明确文案，不只用图标：

- 加载中：`加载中…`（`DeviceTable.vue`，`.fd-empty` 样式）
- 空态：`还没有设备接入` + 三步引导（在「接入设备」生成令牌 → 设备上执行 `fdcli join --hub … --token …` → 回来确认在线），见 `DeviceTable.vue` 的 `.fd-blank`。对话页与 agent 页空态沿用同一引导框。
- 错误：`读取设备失败：{{ error }}`（`DeviceTable.vue` 的 `.fd-error-block`；
  文案用 `读取设备失败：` 前缀，`role="alert"`，`.fd-error` 样式；
  原因来自服务端或网络错误，不自行编造）——**同一块内紧随「重试」按钮**
  （`.fd-button fd-button--quiet`，文案「重试」），
  点击只 `emit('retry')`，由 `App.vue` 的 `@retry="loadDevices"` 重新拉取，
  组件自身从不发请求。错误文案与重试按钮同排布局见 `.fd-error-block`
  （`flex` + `flex-wrap` + `align-items: center`）。

四者互斥渲染（错误 → 加载中 → 空态 → 表格），同一时刻只显示一条。

对外明文访问告警是常驻 `role="alert"`，源码用 `data-testid="external-access-warning"` 与
`.external-access-warning` 定位（`App.vue`），固定文案逐字为
「当前通过非回环地址访问且 Hub 未启用内置 TLS，请确认已由 HTTPS 反向代理保护」。
`/api/me` 响应体不可解析时按访问方式未知处理，`external_access` 取 `true` 并显示该告警，
不把无法判断的响应误判为本地访问。告警样式由 `App.vue` 的 scoped
`.external-access-warning` 承担，不新增 `components.css` 类；只使用既有 token
（`--fd-border-width`、`--fd-danger`、`--fd-surface-raised`、`--fd-space-3`、`--fd-space-4`）。

接入页沿用同一告警语义：`.fd-banner` 是有标题的信息块，标题为「接入一台设备」；
令牌生成是一次性成功状态，文案固定为「令牌已生成，只显示这一次」，容器带
`role="status"`（`.fd-status-line`），不给令牌值做动画或自动消失。
令牌读取/生成/撤销失败时复用 `.fd-error-block` + `.fd-error` + `role="alert"`，
分别带「读取令牌失败：」「生成令牌失败：」「撤销令牌失败：」前缀，块内提供「重试」
（仅读取失败时）；复制失败也是 `role="alert"`，文案固定为「复制失败，请手动选中」。
这些状态都同时给出文字与角色语义，颜色只作冗余提示，不把告警含义只压在色值上。

## 6. 键盘与焦点

- DOM 顺序即 Tab 顺序：登录页认证方式 tab 按钮（`LoginPanel.vue` 的登录 tab 与首次设置 tab，
  各自带 `role="tab"` 与 `id`）→ 首次设置 token 输入与新密码输入，或登录密码输入 →
  提交按钮。认证方式 tab 由 `role="tablist"` 容器组织，按钮带显式 `id` 与 `aria-selected`；
  原生 `<button>` 本身可键盘聚焦，不依赖 `tabindex`。
- 登录后的页面导航在 `PageShell` 的 `nav.fd-sidenav` 内，按
  **设备**（`#fd-nav-devices`）→ **agent**（`#fd-nav-agents`）→
  **会话**（`#fd-nav-sessions`）→ **轨迹**（`#fd-nav-trace`）顺序排列；
  当前页带 `aria-current="page"`。顶栏全局动作位于 `.fd-topbar .fd-actions`：
  **刷新**（`#fd-refresh`）→ **改密**（`#fd-change-password`）→
  **登出**（`#fd-logout`）。Tab 顺序始终以 DOM 为准。
- 改密表单 `PasswordForm` 展开后（`App.vue` 的 `v-if="openPasswordForm"`）追加在
  `.fd-workspace__main` 内当前页面之后：**当前密码** `#fd-current-password` →
  **新密码** `#fd-new-password` → **保存新密码**（`type="submit"`）→
  **取消**（不发请求，直接收起表单）→ **错误提示**（失败时 `role="alert"`）。
  收起后焦点序列回到上面的三段。
- 焦点不自动跳转：改密按钮被点击后表单展开在新位置，焦点停在原按钮上，用户继续 Tab 前进。
  组件没有 `autofocus` 或运行时 `.focus()`；测试只断言字段可编辑、按钮可达，不自证焦点。
- 焦点样式只用 `:focus-visible` 伪类：2px 实线 `--fd-accent` outline + 2px offset。
  输入额外把边框改成 `--fd-accent`、底色改成 `--fd-accent-soft`
  （`components.css` 的 `.fd-input:focus-visible`）；按钮只加 outline。禁止移除 outline 而无等价替代。
- 按钮与输入使用原生 `<button type="submit">` / `<input>`，键盘 Enter / Space 走浏览器默认行为；
  组件不劫持快捷键。
- hover 用 `:hover` 伪类表达，不用类：输入 `:hover:not(:disabled)` 换边框色与底色，
  按钮 `:hover` 换 `--fd-accent-soft` 底色，表格行 `tbody tr:hover` 换 `--fd-surface-raised` 底色。
- active 用 `:active` 伪类：输入 `:active:not(:disabled)` 把边框改成
  accent，按钮 `:active` 反色并 `translateY(1px)`。
- **隐藏 vs 禁用（唯一规则，第 1 节与本节同一条）**：
  - 能力不存在 → 控件不渲染。例：未登录时不渲染刷新 / 改密 / 登出与改密表单
    （`App.vue` 的 `v-else` 块）；当前实现**没有**任何灰按钮或「暂不支持」占位。
  - `:disabled="loading"` 有两个用例：刷新按钮（`#fd-refresh`）与错误态重试按钮
    （`DeviceTable.vue` 的「重试」）。两处请求进行中表格同时显示 `加载中…`，
    禁用态不是唯一反馈。
  - 临时不可用（请求进行中）→ 可以用 `disabled` 阻止重复提交，但必须同时有可见反馈，
    禁用态不能是唯一反馈。`components.css` 给 `.fd-input:disabled` 降透明度到 0.55 并设
    `cursor: not-allowed`；**按钮没有定义任何 `:disabled` 样式**，因此按钮禁用时必须另有文字反馈
    （如把按钮文案换成「提交中…」或显示加载文案），不能指望按钮自己变灰。
- `prefers-reduced-motion`：`components.css` 的 `@media (prefers-reduced-motion: reduce)`
  关闭全部过渡动画；当前组件本身也没有装饰性动画，关闭与否不影响可理解性。

## 7. 组件最小集

所有组件类名以 `fd-` 前缀，样式定义在 `components.css`。**状态完全由原生伪类表达**：
`components.css` 里**没有任何** `is-focus` / `is-active` / `is-disabled` / `is-hover`
选择器，`.vue` 组件也不使用这些类；焦点 / hover / active / disabled 一律用
`:focus-visible` / `:hover` / `:active` / `:disabled`。状态点用 `.fd-status--online`
/ `.fd-status--offline` 这类语义组合词，见第 5 节。

组件结构（按选择器定位，不写行号）：

| 组件 | 选择器 | 结构 | 交互状态 |
|---|---|---|---|
| 页面外壳 | `.fd-shell`，`.fd-shell--login` | `<main>` | 不交互 |
| 工作区 | `.fd-workspace`，`.fd-workspace__body`，`.fd-workspace__main` | 顶栏 + 左导航 + 主区 | 不交互，只负责布局 |
| 页面导航 | `.fd-sidenav`，`.fd-navitem`，`.fd-navitem--active` | 四个 `<button>`，当前页 `aria-current="page"` | hover / focus-visible / 当前页强调 |
| 页面容器 | `.fd-page`，`.fd-page--devices`，`.fd-page--agents`，`.fd-page--placeholder` | 页面标题、说明与内容 | 不交互；左侧强调色区分页面 |
| 阶段标签 | `.fd-stage` | 顶栏品牌旁文字 | 不交互 |
| 卡片 | `.fd-card`，`.fd-card--login` | 单边框容器 | 不参与 Tab |
| 卡片标题 | `.fd-card__title` | `<h2>` | 不交互 |
| 页面标题 | `.fd-page-title` | `<h1>` | 不交互 |
| 认证方式 tabs | `.fd-tabs`，`.fd-tab`，`.fd-tab[aria-selected='true']` | 两个 `<button role="tab">` | accent 边框 + accent 文字表示选中；无单独 hover 规则 |
| 标签 | `.fd-label` | 小号次文本，位于输入上方 | 不单独交互 |
| 输入 | `.fd-input` | `<label>` + `<input>` | hover 换色、focus outline、active 边框、disabled 降透明 |
| 字段容器 | `.fd-field` | 包一组标签 + 输入 | 不交互 |
| 提示 | `.fd-hint` | 小号次文本 | 不交互 |
| 按钮 | `.fd-button` | `<button>` + 文字 | hover 底色、focus outline、active 下压；无 disabled 样式 |
| 次要按钮 | `.fd-button--quiet` | 与 `.fd-button` 叠加使用：`background: transparent`、边框取 `--fd-border`、文字取 `--fd-text-muted`；改密 / 登出 / 取消 / 设备页刷新 / 错误态「重试」全部用它 | 共用 `.fd-button` 的盒子与 outline；hover 换 `--fd-text-muted` 边框 + `--fd-surface-raised` 底；focus-visible 把 outline 改成 `--fd-text-muted`；active 文字提亮到 `--fd-text` 并 `translateY(1px)`，**不**做反色 |
| 错误 | `.fd-error` | `<p role="alert">`，`--fd-danger` | 仅文字 |
| 错误区块 | `.fd-error-block` | `flex` + `flex-wrap` + `align-items: center`，包住错误文字与「重试」按钮 | 不交互，只是布局容器 |
| 危险横幅 | `.fd-banner--danger` | 与 `.fd-banner` 叠加：边框取 `--fd-danger`。用于「Hub 不在回环地址」这类要在令牌旁边再说一次的告警 | 不交互；文字始终写明风险，不靠颜色 |
| 危险按钮 | `.fd-button--danger` | 与 `.fd-button` 叠加：边框与文字取 `--fd-danger`，hover 反色为 `--fd-danger` 底 + `--fd-bg` 文字 | 只用于「确定撤销」这类不可逆动作 |
| 接入页 | `.fd-page--join`，`.fd-join__steps`，`.fd-join__step`，`.fd-join__step-label`，`.fd-join__tokens`，`.fd-join__toolbar` | `<section data-page="join-device">`；编号步骤（`<ol>` 去掉列表样式），每步一行说明 + `.fd-command`；令牌区用 `.fd-join__tokens` 与命令行之间加顶部分隔线 | 不交互，只有内部按钮参与 Tab |
| 命令块 | `.fd-command`，`.fd-command__code`，`.fd-command__copy` | `code` 可横向滚动，右侧「复制」按钮用 `.fd-button--quiet` | hover / focus-visible / active 沿用 `.fd-button` |
| 一次性状态 | `.fd-status-line` | `<p role="status">`，固定文案「令牌已生成，只显示这一次」 | 仅文字，不自动消失 |
| 令牌工具区 | `.fd-token-toolbar`，`.fd-token-list`，`.fd-token-row`，`.fd-token-row__id`，`.fd-token-row__time` | 「未使用 N 个」+「生成令牌」，下方逐行显示 token_id 前 8 位、创建时间与「撤销」 | 按钮 hover / focus-visible / active 沿用 `.fd-button` |
| 表格容器 | `.fd-table-wrap` | 横向滚动 + 边框 | 不交互 |
| 表格 | `.fd-table`，单元格，表头 | `<table>` 语义，`<th scope="col">` | 行 hover 高亮，行不当按钮 |
| 数字列 | `.fd-table__id` / `.fd-table__time` / `.fd-table__agents` | `font-variant-numeric: tabular-nums`；只有这三个类，`fingerprint` **没有**自己的选择器；`.fd-table__agents` 额外 `white-space: nowrap`，计数行不折行 | 不交互 |
| 空态 | `.fd-empty` | 居中次文本 | 仅文字 |
| 状态 | `.fd-status`，`.fd-status-dot`，`.fd-status--online`，`.fd-status--offline` | `aria-hidden` 圆点 + 相邻状态文字 | 随 `fd-status--online/offline` 变化；不改变 Tab 顺序 |
| 操作区 | `.fd-topbar .fd-actions` | `display: flex` + `flex-wrap: wrap` + `justify-content: flex-end` + `gap: var(--fd-space-3)`，包住刷新 / 改密 / 登出 | 不交互，只是布局容器 |

`LoginPanel`、`DeviceTable`、`PasswordForm`、`PageShell`、`PagePlaceholder`、`DeviceOverview`、`AgentDetail`、`JoinDevicePage` 与 `.fd-topbar .fd-actions` 是上述最小集的组合，不引入额外视觉语言。
`.fd-table__fingerprint` **不存在**：设备表只有「设备」列（显示名优先，缺省为 node_id）。

## 8. 原型（结构示意）

```text
Foundry · 阶段 0 · 接入与对话                    ← .fd-topbar
                             [刷新] [改密] [登出]    ← .fd-topbar .fd-actions
┌──────────┬───────────────────────────────────────────────┐
│ 设备     │ 设备                                          │
│         │ 接入一台设备                                   │
│         │ 1) 在这台设备上执行（令牌只显示一次）：         │
│         │ fdcli join --hub ws://host --token <token> [复制]│
│         │ 2) 之后直接运行：fdcli                    [复制]│
│         │ 令牌：<未使用 2 个>                 [生成令牌] │
│         │ 01234567  创建 2026-11-28T01:02:03Z   [撤销]    │
│ agent    │ 设备              状态    agent    最近心跳  │
│ 会话     │ 3f2a…9c01（32 位） ● 在线  2 个 · 可用 1  2026…│
│ 轨迹     │ 8b7d…41ae（32 位） ○ 离线  —        2026-…Z   │
└──────────┴───────────────────────────────────────────────┘
  ↑ .fd-sidenav       ↑ .fd-workspace__main / .fd-page--devices

接入页是独立场景页（`data-page="join-device"`），不再位于 `.fd-page--devices` 内；生成成功时命令块上方追加
`role="status"` 的「令牌已生成，只显示这一次」，读取失败时改为 `.fd-error-block`
（错误文字 + 「重试」），加载中与空列表分别显示「加载中…」与「还没有令牌…」。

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

登录（未登录时替换上面的整块，`main.fd-shell--login` 只水平居中、顶部留 `--fd-space-6`；
tab 标签「登录」选中时显示下面这张的输入与按钮）：
┌──────────────────────┐
│  登录 Foundry     │
│  [登录][首次设置]    │
│  密码                │
│  [••••••••••••]      │
│  [ 登录 ]            │
│  （错误时显示原因）  │
└──────────────────────┘

首次设置 tab 选中时，同一个卡片换成（注意 token 标签是英文 `Setup token`）：
┌──────────────────────┐
│ 首次设置 Foundry  │
│  [登录][首次设置]    │
│  Setup token         │
│  [________________]  │
│  新密码              │
│  [••••••••••••]      │
│  [ 首次设置 ]        │
│  （错误时显示原因）  │
└──────────────────────┘
```

- 只有**一个**设备 ID 列：`crates/identity/src/lib.rs` 的 `node_id()` 与
  `fingerprint()` 恒等，分成两列只会重复显示同一个 32 位十六进制串。接口仍返回两个字段
  （`crates/hub/src/http.rs` 的 `DevicePayload` 含 `node_id` 与 `fingerprint`），
  但前端只渲染 `node_id`。
- 登录卡片顶部是「登录 / 首次设置」两个 tab（`LoginPanel.vue` 的 `role="tablist"` 容器，
  两个 `role="tab"` 按钮），标题为 `登录 Foundry` / `首次设置 Foundry`。
  首次设置分支的 token 字段标签是英文 `Setup token`，密码标签为 `新密码`；
  登录分支的标签为 `密码`。两个提交按钮都在各自表单末尾。
- 时间列原样显示服务端毫秒时间戳转成的 ISO 字符串，空心跳显示 `—`（`packages/web/src/api.ts`）。
- 设备页从 `App.vue` 的已登录模板渲染，DOM 顺序为：
  `PageShell` 顶栏与左侧导航 → `.fd-page--devices`（内含 `DeviceOverview`，它再包 `DeviceTable`；
  选中 agent 时该位置换成 `AgentDetail`）
  → `role="alert"` 的顶部错误段落 → 改密表单 `PasswordForm` → 快捷键面板 `data-testid="shortcut-help"`。
- 接入页是独立场景页 `data-page="join-device"`（`JoinDevicePage.vue`），**不再嵌在设备页里**；
  令牌明文、命令块与撤销确认都在这一页。
- **侧栏分两组，管理项钉在底部**（`PageShell.vue`）：上组 `data-group="scenes"`
  依次是 `#fd-nav-conversation` / `#fd-nav-agent`；下组
  `data-group="devices"` 带 `fd-sidenav__group--bottom`（靠 `margin-top: auto` 贴底），
  依次是 `#fd-nav-device` / `#fd-nav-join`，其后是主题分段按钮
  `#fd-theme-dark` / `#fd-theme-light` / `#fd-theme-eye`（`role="group"` +
  `aria-pressed`，选中态反色）。
- **登录后落在设备页**：`App.vue` 的 `activePage` 初值为 `'device'`，
  `onMounted` 探到已认证会话、登录成功、登出、回登录四处都复位为 `'device'`。
  对话 / agent / 接入设备三个页面均由侧栏导航或快捷键进入。
- 快捷键面板是 `App.vue` 内的 `position: fixed` 卡片（右下角），
  由 `?` 打开、`Esc` 或 `#fd-help-close` 关闭；表格为 `dt`（按键，等宽、`--fd-accent`）
  + `dd`（说明，`--fd-text-muted`）两列。
- **刷新 / 改密 / 登出三个按钮同处 `PageShell` 的 `.fd-topbar .fd-actions` 内**
  （`#fd-refresh` / `#fd-change-password` / `#fd-logout`），视觉上是一行右对齐的全局操作区；
  页面切换不会改变这三个按钮的位置。三者统一 `class="fd-button fd-button--quiet"`。
 - 设备读取失败时，错误块显示 `读取设备失败：{{ error }}` 并在同一行给出
   「重试」按钮，点击 `emit('retry')`，由 `App.vue` 的 `@retry="loadDevices"` 重新拉取——
   组件自身不发请求。
 - 接入页失败时，错误块复用 `.fd-error-block` / `.fd-error` / `role="alert"`，
   文案为 `读取令牌失败：` / `生成令牌失败：` / `撤销令牌失败：` 加原因；只有读取失败
   提供「重试」，由 `App.vue` 的 `@retry="loadTokens"` 重新拉取。

## 9. 原型与实现差异

原型与本节以外的示意图曾经描述的下列要素，当前实现中**不存在**，实现以本节为准：

1. **没有独立的「指纹」列**：`node_id` 与 `fingerprint` 恒等（`crates/identity/src/lib.rs`），
   前端合并为单列「设备 ID」，`fingerprint` 字段保留在类型里但不渲染。接口
   `DevicePayload` 仍同时返回两个字段。`components.css` 里**没有** `.fd-table__fingerprint` 选择器。
2. **没有「警告 / 等待」色**：`tokens.css` 不定义警告色 token，`components.css` 也不写
   任何裸色值（判据：`packages/web/src/styles/tokens.test.ts` 扫 `components.css` 的十六进制与
   `rgb()` 字面量，必须为空）。对外告警使用 `--fd-danger` / `--fd-surface-raised`
   / `--fd-border-width` 等既有 token；告警容器是 `App.vue` scoped `.external-access-warning`，
   未新增 `.fd-banner--warn`。需要警告语义时先在第 2 节加 token 再实现。
3. **`--fd-space-1`（4px）已存在**（v0.6.0 起）：间距 token 从 `--fd-space-1` 到
   `--fd-space-7` 连续定义，用法见第 4 节。旧版本本文曾写「没有 `--fd-space-1`」，**已作废**。
4. **没有任何 `is-*` 状态类**：`is-hover` / `is-focus` / `is-active` / `is-disabled`
   均已在 `components.css` 中删除，`.vue` / `.ts` 零消费；hover/focus/active/disabled
   一律用原生伪类，见第 6、7 节。
5. **没有灰按钮**：能力缺失的控件直接不渲染。次要动作用 `.fd-button--quiet`（与 `.fd-button`
   叠加），`components.css` 定义 `background: transparent`、`border-color: var(--fd-border)`、
   `color: var(--fd-text-muted)`；hover / focus-visible / active 用原生伪类，
   active 只提亮文字并下压 1px，不反色。共五处使用：刷新、改密、登出、取消、错误态「重试」。
6. **登出 / 改密入口已实现，不再是差异项**：顶栏 `.fd-topbar .fd-actions` 渲染 `#fd-change-password`
   与 `#fd-logout`，分别调用 `packages/web/src/api.ts` 的 `changePassword()` 与 `logout()`；
   改密由 `PasswordForm.vue` 就地展开，成功后收起，失败时在表单内 `role="alert"` 显示原因。
   后端端点为 `POST /api/logout`、`POST /api/password`。
   旧版本本文曾写「没有登出 / 改密入口」，**已作废**。
7. **表格行本身没有点击交互**：表格行只 hover 高亮，不可点击；
   在线设备行有明确的「查看 agent」按钮，用于展开/收起 agent 面板，离线设备不渲染该按钮。
8. 时间列原样显示服务端毫秒时间戳转成的 ISO 字符串，空心跳显示 `—`
   （`packages/web/src/api.ts`），没有「刚刚 / 5 分钟前」这类相对时间。
9. **错误态「重试」按钮已实现，不再是差异项**：设备读取失败时错误块里同时有
   `读取设备失败：{{ error }}` 与「重试」按钮，按钮只 `emit('retry')`，
   由 `App.vue` 的 `@retry="loadDevices"` 重新拉取。`.fd-error-block`
   把两者排成一行并允许换行。
10. **接入页没有新增告警色**：`.fd-banner` 用 `--fd-border` / `--fd-surface`
    / `--fd-bg` 等既有 token，一次性成功用 `role="status"` 文字表达，错误仍用
    `--fd-danger`。对外明文访问告警同样只用既有 token，由 `App.vue` scoped
    `.external-access-warning` 承担，不新增 `.fd-banner--warn`，也不引入警告色 token。

## 10. 状态

本文替代原占位文档，作为 v0.3.0 子任务 1 的交付物；所有定位均为符号 / 选择器 / 文案，
不依赖行号。后端接口或组件增删时，必须重新核对第 2、4、5、6、7、8、9 节的清单。
