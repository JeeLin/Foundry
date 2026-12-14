# 设计语言与组件样式

> Foundry Web 的设计语言（**v2 全量集**，v0.6.0 起）。本文是可执行规范：
> `packages/web/src/styles/tokens.css` 是颜色 / 字体 / 间距 / 圆角 / 动效的唯一前端真相源，
> `packages/web/src/styles/components.css` 是本文定义的基础组件的唯一样式真相源。
> 页面不得写死颜色、字号或间距数值。
>
> 适用范围：登录与首次设置、首页（输入框 + 三栏 + 最近对话）、项目页任务板、设置（设备 / agent / 资源库 / 环境档）、对话工作区、接入设备。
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
| 悬浮底色 | `--fd-surface-raised` | `#16181a` | 输入 hover、表格行 hover、弹出层 |
| 边框 | `--fd-border` | `#23262a` | 面板、输入框、表格分隔线 |
| 强边框 | `--fd-border-strong` | `#34383d` | 引导区虚线框 |
| 主文本 | `--fd-text` | `#f7f8f8` | 标题、正文、输入值 |
| 正文 | `--fd-text-body` | `#d0d6e0` | 段落正文 |
| 次文本 | `--fd-text-muted` | `#8a8f98` | 表头、标签、辅助说明 |
| 弱文本 | `--fd-text-faint` | `#62666d` | 侧栏分组标题、空态提示 |
| 强调 | `--fd-accent` | `#5e6ad2` | 主按钮、focus、当前项、品牌标记 |
| 强调底色 | `--fd-accent-soft` | `rgba(113, 112, 255, 0.14)` | 输入聚焦底色、当前导航项 |
| 危险 / 错误 | `--fd-danger` | `#ff7b72` | 错误文字、失败状态 |
| 成功 / 在线 | `--fd-success` | `#56d364` | 在线状态点、成功文案 |
| 警告 | `--fd-warning` | `#f5a623` | 需要留意但不属于错误的提示色 |
| 焦点环 | `--fd-focus-ring` | `rgba(113, 112, 255, 0.6)` | `outline` 颜色，统一焦点可见性 |
| 浮起阴影 | `--fd-shadow-raised` | `0 1px 0 rgba(255,255,255,0.03), 0 12px 32px rgba(0,0,0,0.48)` | 弹出层、悬浮卡片 |

除上表外，`tokens.css` 还通过以下 token 承载交互与布局语义；新增任何
`--fd-*` token 时，必须同时在本文列明用途：

| 语义 | token | 用途 |
|---|---|---|
| 强调悬停色 | `--fd-accent-hover` | 主按钮等强调控件的悬停底色 |
| 强调按压色 | `--fd-accent-press` | 主按钮等强调控件的按压缩放色 |
| 强调色上的文字 | `--fd-accent-on` | 强调底色之上可读的文字颜色 |
| 强调边框宽度 | `--fd-accent-border-width` | 焦点环、强调选中态的边框宽度 |
| 遮罩底色 | `--fd-backdrop` | 模态与浮层背景的半透明遮罩色 |
| 抽屉阴影 | `--fd-shadow-drawer` | 任务详情右侧抽屉的横向投影 |
| 任务板列最小宽 | `--fd-board-column-min` | 项目页任务板列的最小宽度 |
| 内容最大宽度 | `--fd-content-max` | 页面正文区的最大宽度 |
| 工作区最大宽度 | `--fd-content-workspace-max` | 对话工作区（三列并排）的主区最大宽度：工作区不是阅读栏，中间列是唯一交互面，套用正文上限会压到屏宽四分之一 |
| 中等字重 | `--fd-font-weight-medium` | 次级强调文字的字重 |
| 图标尺寸 | `--fd-icon-size` | 导航与操作图标的统一尺寸 |
| 行高（布局） | `--fd-row-height` | 左栏与表格行的统一行高 |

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
  用户在左栏的三个 `aria-pressed` 分段按钮切换并写回。`initTheme` 在挂载前
  写 `document.documentElement.dataset.theme`，避免首帧闪色。深色是产品基调，
  系统浅色偏好不能决定首屏（用户裁定，2026-12-02）。

## 3. 字体与字号

- 字体族：正文 `--fd-font-sans`（系统 sans 栈），ID/路径/指纹与快捷键用 `--fd-font-mono`：系统 monospace 栈（ui-monospace, SFMono-Regular,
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
  `--fd-radius-lg`=8px（弹层、大卡片）。边框宽度 `--fd-border-width`=1px。
- 布局宽度：`--fd-sidebar-width`=240px、`--fd-content-max`=1080px、
  `--fd-content-workspace-max`=1680px（对话三列工作区专用，正文仍走
  `--fd-content-max`）、`--fd-board-column-min`=240px。
- 动效：`--fd-duration-fast`=120ms、`--fd-ease`；
  `prefers-reduced-motion: reduce` 下时长归零，不依赖动效也能完整理解界面。
- 页面外壳 `.fd-shell`：登录后是**满宽 app frame**——`grid`、无内边距、无最大宽，
  把视口高度整块交给 `PageShell.vue` 的 `.fd-app`（`display: flex`（左栏 240px + 主区 flex-1）、
  `min-height: 100vh`），48px 左栏贴顶、主区自己滚动。**不要**给已登录态重新加
  `max-width` 或 `place-content: center`：那会把工作台压成一条居中的窄栏，顶部留出死白带。
  登录态追加 `.fd-shell--login`：`justify-self: center`、最大宽 `120ch`、
  `padding-top: --fd-space-6`，**只水平居中、不垂直居中**。
- 登录后的全局框架由左栏 `aside.fd-siderail` 与页面主区组成：左栏顶部是
  `span.fd-siderail__brand` 纯文字字标「FOUNDRY」，其下是 ⌘K 搜索输入
  （`#fd-rail-search`，Enter 跳首页派活框），再下是 `nav.fd-siderail__nav` 三个链接
  （首页 / 项目 / 设置，`a.fd-siderail__nav-link`，当前页 `.is-active`，各带 `g h/p/s` 键提示），
  左栏底部是 `a.fd-siderail__chat`「直接对话」、`button#fd-open-help`「快捷键 ?」
  与 `details.fd-siderail__menu`「更多」（刷新 / 修改密码 / 退出登录 / 黑暗 / 明亮 / 护眼）。
  会话列表只出现在对话态的 `.fd-chat-shell__sessions` 三栏左栏里；设备 / agent /
  资源库 / 环境档归到设置页分区。窄屏下左栏收为顶部横条并隐藏搜索框与键提示，
  导航顺序不变；项目任务板横向滚动、已完成列折叠。
- 登录面板 `.fd-card--login`：单列、宽 `min(380px, 100%)`；
  标签在输入上方（`.fd-label`），提交按钮紧随输入下方（`.fd-field` 下外边距
  `--fd-space-4`）。
- 首页 `.fd-home`（`HomePage.vue`，数据来自 `GET /api/home`）：页面标题之下先是派活
  输入框 `.fd-home__composer`（项目下拉含「未归入项目 / 草稿」+ 一句话输入），
  其下是 pending / running / review 三栏（`.fd-home__columns`：待办 / 在跑 / 待验收），
  再下是「最近对话」折叠区 `.fd-home__recent`。首页只回答「现在在做什么」，不堆设备 / agent 信息。
- 项目页 `.fd-project`：顶部是项目切换 `#fd-project-switch` 与「新建任务」等动作，
  主体是 `.fd-project-board` 五列任务板（待办 / 在跑 / 待验收 / 失败 / 已完成折叠），
  窄屏下 `.fd-board` 横向滚动 + `scroll-snap-type: x proximity`，列保持最小宽度。
  不编进度百分比，只显示等待秒数 + 最后动作 + 失败原因。
- 设置页 `.fd-settings`：以 `nav.fd-settings__nav` 切换设备 / agent / 资源库三个分区；
  设备分区含设备表与权限确认；agent 分区列 **Hub 全量 agent**，首列固定为「归属设备」
  （`agent.node_id`），先呈现三态诊断（没找到 / 起不来 / 能用）再展示能力与原因；
  资源库分区含「资源库」表与「环境档」表（`.fd-settings__profile-card`）。
  「环境档」不是独立左栏页签，而是资源库分区内的一张卡片。
- 对话态 `.fd-chat-shell`：三栏为会话列表 `.fd-chat-shell__sessions`、
  会话主区 `.fd-chat-shell__main`、权限确认 `.fd-chat-shell__permissions`；
  会话列表只在对话态出现。接入页 `.fd-page--join` 呈现编号接入步骤，
  不伪造会话数据或事件流。
- 信息密度优先：单元格上下内边距 `--fd-space-2`，无卡片阴影、无渐变。

## 5. 状态与层级

设备状态只有两个值，来自 `/api/devices` 的 `status` 字段，使用「文字 + 状态点」双通道：

| 状态值 | 文案 | 状态点 | 实现位置 |
|---|---|---|---|
| `online` | 在线 | 实心圆 `●`，`--fd-success` | `DeviceTable.vue` 的 `DEVICE_STATUS_ONLINE` 文案 + `.fd-status--online .fd-status-dot` |
| `offline` | 离线 | 空心 circle `○`，`--fd-text-muted` | `DeviceTable.vue` 的 `DEVICE_STATUS_OFFLINE` 文案 + `.fd-status--offline .fd-status-dot` |

状态点由 `.fd-status` 容器（`inline-flex` + `gap`）包住
`.fd-status-dot`（8px 圆点，`aria-hidden`）与相邻文字；状态类名是组合词
`.fd-status--online` / `.fd-status--offline`。唯一的 `is-*` 类是左栏当前页链接
`.fd-siderail__nav-link.is-active`，不用于状态点。

agent 面板与后续会话五态沿用同一规则：每个状态有固定中文文案 + 固定形状，
颜色仅作冗余提示。加载、空态、错误态也使用明确文案，不只用图标：

- 加载中：`加载中…`（`DeviceTable.vue`，`.fd-empty` 样式）
- 空态：`还没有设备接入` + 三步引导（在「接入设备」生成令牌 → 设备上执行 `fdnode join --hub … --token …` → 回来确认在线），见 `DeviceTable.vue` 的 `.fd-blank`。对话页与 agent 页空态沿用同一引导框。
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
- 登录后的页面导航在 `PageShell` 的 `nav.fd-siderail__nav` 内，按
  **首页**（`#fd-nav-home`）→ **项目**（`#fd-nav-project`）→
  **设置**（`#fd-nav-settings`）顺序排列；随后是 `a.fd-siderail__chat`
  「直接对话」（`#fd-nav-conversation`）与快捷键按钮 `#fd-open-help`，再进入 `details.fd-siderail__menu`
  「更多」里的 **刷新**（`#fd-refresh`）→ **修改密码**（`#fd-change-password`）→
  **退出登录**（`#fd-logout`）→ 三套主题按钮。当前页同时带 `.is-active` 与
  `aria-current="page"`。Tab 顺序始终以 DOM 为准。
- 改密表单 `PasswordForm` 展开后（`App.vue` 的 `v-if="openPasswordForm"`）追加在
  已登录页面主区之后、快捷键面板之前：**当前密码** `#fd-current-password` →
  **新密码** `#fd-new-password` → **保存新密码**（`type="submit"`）→
  **取消**（不发请求，直接收起表单）→ **错误提示**（失败时 `role="alert"`）。
  收起后焦点序列回到左栏。
- 焦点不自动跳转：改密按钮被点击后表单展开在新位置，焦点停在原按钮上，用户继续 Tab 前进。
  组件没有 `autofocus` 或运行时 `.focus()`；测试只断言字段可编辑、按钮可达，不自证焦点。
- 焦点样式只用 `:focus-visible` 伪类：2px 实线 `--fd-accent` outline + 2px offset。
  输入额外把边框改成 `--fd-accent`、底色改成 `--fd-accent-soft`
  （`components.css` 的 `.fd-input:focus-visible`）；按钮只加 outline。禁止移除 outline 而无等价替代。
- 按钮与输入使用原生 `<button type="submit">` / `<input>`，键盘 Enter / Space 走浏览器默认行为；
  组件不劫持快捷键。
- hover 用 `:hover` 伪类表达，不用类：输入 `:hover:not(:disabled)` 换边框色与底色，
  主按钮 `:hover` 换 `--fd-accent-press` 底色，表格行 `tbody tr:hover` 换 `--fd-surface-raised` 底色。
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

所有组件类名以 `fd-` 前缀，样式定义在 `components.css`。焦点 / hover / active /
disabled 一律用原生伪类 `:focus-visible` / `:hover` / `:active` / `:disabled`；
状态点用 `.fd-status--online` / `.fd-status--offline` 这类语义组合词（见第 5 节）。
唯一的 `is-*` 类是左栏当前页链接 `.fd-siderail__nav-link.is-active`
（`PageShell.vue` + `components.css`），属于导航选中态，不是通用状态机。

组件结构（按选择器定位，不写行号）：

| 组件 | 选择器 | 结构 | 交互状态 |
|---|---|---|---|
| 页面外壳 | `.fd-shell`，`.fd-shell--login` | `<main>` | 不交互 |
| 全局框架 | `.fd-app` | `div.fd-app`（`PageShell.vue`）包住 240px 左栏与页面主区 | 不交互，只负责布局 |
| 左侧栏 | `.fd-siderail`，`.fd-siderail__brand`，`.fd-siderail__nav`，`.fd-siderail__nav-link`，`.fd-siderail__footer`，`.fd-siderail__chat`，`.fd-siderail__menu` | `aside.fd-siderail`：品牌 FOUNDRY + ⌘K 搜索 + 首页 / 项目 / 设置 + 直接对话 / 快捷键 + 更多菜单 | 当前页 `.is-active` + `aria-current="page"`；hover / focus-visible |
| 页面容器 | `.fd-page`，`.fd-home`，`.fd-project`，`.fd-settings`，`.fd-page--join` | 页面标题、说明与内容；首页 composer + 三栏 + 最近对话、项目页项目切换 + 五列任务板、设置页设备 / agent / 资源库分区 | 不交互；按页面用途取布局变体 |
| 对话三栏 | `.fd-chat-shell`，`.fd-chat-shell__sessions`，`.fd-chat-shell__main`，`.fd-chat-shell__permissions` | 仅对话态：会话列表（左）/ 会话主区（中）/ 权限确认（右）；会话列表只在这里出现 | 会话项 hover / `aria-current='page'`；窄屏下右栏先收起 |
| 设置分区导航 | `.fd-settings__nav`，`.fd-settings__tab` | `nav.fd-settings__nav` 内三个按钮（设备 / agent / 资源库）；环境档是资源库分区内的卡片 | 当前分区 `aria-current`；hover / focus-visible |
| 任务板 | `.fd-board`，`.fd-board__column`，`.fd-project-board__card` | 五列（待办 / 在跑 / 待验收 / 失败 / 已完成折叠），窄屏横向滚动 + 列可折叠 | 卡片 hover / focus-visible；折叠列用 `<details>` |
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
| 令牌工具区 | `.fd-join__toolbar`，`.fd-token-list`，`.fd-token-row`，`.fd-token-row__id`，`.fd-token-row__time` | 「未使用 N 个」+「生成令牌」，下方逐行显示 token_id 前 8 位、创建时间与「撤销」 | 按钮 hover / focus-visible / active 沿用 `.fd-button` |
| 表格容器 | `.fd-table-wrap` | 横向滚动 + 边框 | 不交互 |
| 表格 | `.fd-table`，单元格，表头 | `<table>` 语义，`<th scope="col">` | 行 hover 高亮，行不当按钮 |
| 数字列 | `.fd-table__id` / `.fd-table__time` / `.fd-table__agents` | `font-variant-numeric: tabular-nums`；只有这三个类，`fingerprint` **没有**自己的选择器；`.fd-table__agents` 额外 `white-space: nowrap`，计数行不折行 | 不交互 |
| 空态 | `.fd-empty` | 居中次文本 | 仅文字 |
| 状态 | `.fd-status`，`.fd-status-dot`，`.fd-status--online`，`.fd-status--offline` | `aria-hidden` 圆点 + 相邻状态文字 | 随 `fd-status--online/offline` 变化；不改变 Tab 顺序 |
| 左栏操作区 | `.fd-siderail__footer`，`details.fd-siderail__menu` | 左栏底部「直接对话」与「快捷键」常驻，页脚上方留空；「更多」折叠菜单包住刷新 / 修改密码 / 退出登录 / 主题，向上弹出 | 按钮 hover / focus-visible；刷新进行中文案「刷新中…」 |

`LoginPanel`、`HomePage`、`ProjectPage`、`TaskBoard`、`SettingsPage`、`DeviceTable`、`AgentTable`、`PasswordForm`、`PageShell`、`ConversationWorkspace`、`PermissionPanel`、`JoinDevicePage` 与 `.fd-siderail__footer` / `details.fd-siderail__menu` 是上述最小集的组合，不引入额外视觉语言。
`.fd-table__fingerprint` **不存在**：设备表只有「设备」列（显示名优先，缺省为 node_id）。

## 8. 原型（结构示意）

```text
FOUNDRY / [搜索 ⌘K] / [首页 g h] [项目 g p] [设置 g s] / [直接对话] [快捷键 ?] [更多 ▾]  ← aside.fd-siderail (240px)
┌──────────────────────────────────────────────────────────┐
│ 首页                                                     │
│ 今天要做什么 [项目▾] [一句话输入____] [开始]          │
│ 待办             在跑             待验收               │
│ 最近对话 ▸                                           │
└──────────────────────────────────────────────────────────┘
  ↑ .fd-page.fd-home / .fd-home__composer / .fd-home__columns / .fd-home__recent

项目页 = 项目切换 + 五列任务板（窄屏横向滚动，已完成列折叠）：
┌──────────────────────────────────────────────────────────┐
│ 项目  [Foundry ▾] [归档项目] [新建项目] [+ 新建任务]      │
│ ┌──────┬──────┬──────┬──────┬──────────┐                 │
│ │ 待办 │ 在跑 │待验收│ 失败 │已完成(折)│  ← .fd-board    │
│ └──────┴──────┴──────┴──────┴──────────┘                 │
└──────────────────────────────────────────────────────────┘

对话态三栏（会话列表只在对话态出现）：
┌────────────┬──────────────────────────┬──────────────┐
│ 会话       │ 对话主区                 │ 权限请求     │
│ • 会话 A   │ (ConversationWorkspace)  │ 本机应答，   │
│ • 会话 B   │                          │ 不经 Hub     │
│ [导入]     │                          │ 暂无记录     │
└────────────┴──────────────────────────┴──────────────┘
  ↑ .fd-chat-shell__sessions / __main / __permissions

接入页是独立场景页（`data-page="join-device"`），不再位于 `.fd-page--devices` 内；生成成功时命令块上方追加
`role="status"` 的「令牌已生成，只显示这一次」，读取失败时改为 `.fd-error-block`
（错误文字 + 「重试」），加载中与空列表分别显示「加载中…」与「还没有令牌…」。

读取失败时，同一张卡片里只显示错误块（替换表格）：
┌──────────────────────────────────────────────────────────┐
│ 设备                                                     │
│ 读取设备失败：{原因}                        [重试]       │
└──────────────────────────────────────────────────────────┘

点「修改密码」后，改密表单追加在页面主区之后：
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
- 首页从 `App.vue` 的已登录模板渲染，DOM 顺序为：
  `PageShell` 全宽左栏 → `.fd-page.fd-home`（`HomePage.vue`：composer 输入框 → pending / running / review 三栏 → 最近对话）→ 改密表单 `PasswordForm`
  → 快捷键面板 `data-testid="shortcut-help"`。点左栏「项目」切到 `.fd-project` 任务板，
  点「设置」切到 `.fd-settings` 分区页。
- 接入页是独立场景页 `data-page="join-device"`（`JoinDevicePage.vue`），**不再嵌在设备页里**；
  令牌明文、命令块与撤销确认都在这一页。
- **左侧主导航**（`PageShell.vue`）：左栏 `nav.fd-siderail__nav` 有
  `#fd-nav-home` / `#fd-nav-project` / `#fd-nav-settings` 三个链接，
  后接「直接对话」`#fd-nav-conversation`、「快捷键」`#fd-open-help` 与「更多」`details.fd-siderail__menu`；
  主题按钮 `#fd-theme-dark` / `#fd-theme-light` / `#fd-theme-eye` 位于「更多」菜单里，
  当前主题 `:disabled`（选中态用 `--fd-accent` 文字 + 默认光标表示）。
- **登录后落在首页**：`App.vue` 的 `activePage` 初值为 `'home'`，
  `onMounted` 探到已认证会话、登录成功、登出、回登录四处都复位为 `'home'`。
  项目 / 设置页由左栏导航或快捷键进入；对话由「直接对话」或会话列表进入，
  会话列表只在对话态三栏左栏出现。
- 快捷键面板是 `App.vue` 内的 `position: fixed` 卡片（右下角），
  由 `?` 打开、`Esc` 或 `#fd-help-close` 关闭；表格为 `dt`（按键，等宽、`--fd-accent`）
  + `dd`（说明，`--fd-text-muted`）两列。
- **刷新 / 修改密码 / 退出登录三个按钮同处 `PageShell` 的
  `details.fd-siderail__menu`「更多」菜单里**（`#fd-refresh` / `#fd-change-password` /
  `#fd-logout`），位于左栏底部的菜单区；页面切换不改变入口位置。
  刷新进行中按钮文案切为「刷新中…」并置 `disabled`。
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
2. **警告色已有 token**：`tokens.css` 定义 `--fd-warning`（深色主题 `#f5a623`），
   第 2 节表格列明三主题取值；`components.css` 不写任何裸色值
   （判据：`packages/web/src/styles/tokens.test.ts` 扫 `components.css` 的十六进制与
   `rgb()` 字面量，必须为空）。对外访问告警仍只有文字与角色语义承担风险表达，
   容器是 `App.vue` scoped `.external-access-warning`，未新增 `.fd-banner--warn` 类；
   若后续启用该类，必须先让实现与本文一致，不凭文档虚构类名。
3. **`--fd-space-1`（4px）已存在**（v0.6.0 起）：间距 token 从 `--fd-space-1` 到
   `--fd-space-7` 连续定义，用法见第 4 节。旧版本本文曾写「没有 `--fd-space-1`」，**已作废**。
4. **几乎没有 `is-*` 状态类**：`is-hover` / `is-focus` / `is-disabled` 均已删除；
   唯一保留的 `.fd-siderail__nav-link.is-active` 表示左栏当前页链接，
   属于导航选中态而非通用状态机，见第 6、7 节。
5. **没有灰按钮**：能力缺失的控件直接不渲染。次要动作用 `.fd-button--quiet`（与 `.fd-button`
   叠加），`components.css` 定义 `background: transparent`、`border-color: var(--fd-border)`、
   `color: var(--fd-text-muted)`；hover / focus-visible / active 用原生伪类，
   active 只提亮文字并下压 1px，不反色。共五处使用：刷新、改密、登出、取消、错误态「重试」。
6. **登出 / 改密入口已实现，不再是差异项**：左栏「更多」菜单 `details.fd-siderail__menu` 渲染 `#fd-change-password`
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
11. **左侧主导航 `.fd-siderail`**：v0.11.0 起全局导航是 240px 左栏
    `aside.fd-siderail`（品牌 + ⌘K 搜索 + 首页 / 项目 / 设置 + 直接对话 / 快捷键 + 更多），
    `nav.fd-sidenav` / `.fd-navitem` / `.fd-workspace` 均已不存在。
12. **会话列表只在对话态出现**：`App.vue` 的 `.fd-chat-shell__sessions` 是
    三栏对话的左栏，首页 / 项目 / 设置页不再渲染任何会话列表。
13. **设置页不是第四个左栏页签**：设备 / agent / 资源库是 `nav.fd-settings__nav`
    的分区，环境档是资源库分区内的 `.fd-settings__profile-card`。
14. **首页是输入框 + 三栏 + 最近对话、项目页是五列任务板**：首页
    `.fd-home__composer` / `.fd-home__columns` / `.fd-home__recent`
    （`HomePage.vue`，数据来自 `GET /api/home`）取代旧的设备工作台与项目表；项目页 `.fd-project-board` 五列（待办 / 在跑 / 待验收 / 失败 /
    已完成折叠），窄屏横向滚动、列保持最小宽度。

## 10. 状态

本文替代原占位文档，最近一次按 v0.10.0 左栏导航 / 首页输入框 + 三栏 / 项目任务板 /
设置分区 / 对话三栏收口；所有定位均为符号 / 选择器 / 文案，不依赖行号。
后端接口或组件增删时，必须重新核对第 2、4、5、6、7、8、9 节的清单。
