# Foundry browse E2E

经 `browse`（`@opencode/browser`，命令直接敲 `browse`）驱动真实浏览器跑六条验收流。
脚本只调 `browse` CLI 工具面（`navigate`/`snapshot`/`click`/`fill`/`eval`/`wait_for`），
断言锚文本、状态点与路由 hash，不依赖脆弱选择器。

## 前置

1. `browse install --no-open --no-wait -a none`，并在浏览器侧打开已配对 profile、
   确认扩展连上（`browse status` 显示 `Extension: connected`）。
2. 起一套隔离栈（不碰生产数据）：`mise run dev`（dev hub 的 bind 以
   `packages/web/dev-hub.config.json` 为唯一真相源；前端页面地址由运行环境决定）。
   **脚本不内置 IP/端口**，调用时必须通过 `--base <PAGE_URL>` 传入被测页面完整地址。
3. 首次设置 token 在 Hub 数据目录 `setup-token.txt`；如不在默认位置，
   通过 `--setup-token-file <path>` 显式传入。

## 跑法

```bash
bun scripts/e2e-browse/run.mjs --base "$FOUNDRY_E2E_BASE_URL"
# 已初始化的 Hub：
bun scripts/e2e-browse/run.mjs --base "$FOUNDRY_E2E_BASE_URL" --password "$FOUNDRY_E2E_PASSWORD"
```

`--base` 只接受完整 `http(s)` URL；不要提交真实地址或口令到仓库。

## 六条流与诚实口径

| 流 | 内容 | 无环境时 |
|---|---|---|
| 流1 | 登录/首次设置后默认落对话页 | 读不到 token 且账号已初始化 → SKIP |
| 流2 | 左栏项目直选直达看板 | 无真实项目 → SKIP |
| 流3 | 设备行内展开见三态标签 | 无连入设备 → SKIP |
| 流4 | 新建会话、停止/释放可见 | 无 ready agent → SKIP |
| 流5 | `#/chat/<id>` 直达刷新保持上下文 | 对话面不可达 → FAIL/SKIP 分明 |
| 流6 | 无设备空状态三步接入 + 主按钮 | 设备页不可达 → FAIL |

SKIP 必写原因，FAIL 非零退出；无真 agent 的流永不假 PASS。
截图只作目检证据，不替代交互断言；禁止用 headless 截图冒充流程通过。
