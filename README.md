# Foundry

Foundry 是个人自托管的 agent 调度台：节点主动外联接入后，打开页面就是对话；选择 agent、模型提供商、模型和项目（可选）即可开始，agent 在节点固定工作目录中执行，结果回到 Hub，并统一处理权限确认、步骤进度、Git 合入、通知与审计。
主轴是**对话**；全局对象包括 Git 平台、模型提供商、技能与用户偏好；项目绑定会话（0 或 1 个）并指定环境候选、Git 仓库、合入方式与默认做法；节点 / 资源 MCP / 批准规则属于环境。旧的 `develop` 与 `agent/*` 分支仅作参考；旧实现与旧文档不继承。非 `在跑` 状态可在会话中途换模型（ACP 热切换或重启恢复）或同节点换 agent（同工作目录、摘要续接）。

## 本地开发与构建

工具链由 `mise.toml` 固定（Node 24、Bun、Rust 1.100.1）。本地门禁必须走 `mise`：

```bash
mise run ci        # 逐项执行 lint / fmt / test-doc / cov-gate / check / web-check / web-cov / web-build
mise run dev       # Hub + Vite 调试（Hub 默认 0.0.0.0:8080，Vite 默认 0.0.0.0:3002）
mise run build     # 先构建前端，再编带 embed-web 的 Rust workspace
```

前端命令使用 `bun`，不使用 npm。发布构建必须显式开启 `embed-web`，把 `packages/web/dist` 编译期嵌入 `fdhub`。

## Docker 镜像

```bash
docker build -t fdhub .
docker run --rm -p 8080:8080 -v fdhub-data:/app/data fdhub
```

CI 推送多架构镜像到 GHCR：`ghcr.io/jeelin/fdhub:<tag>`（稳定版同时更新 `:latest`）。镜像打包预构建的静态 `fdhub` 与全部平台 / 架构的 `fdnode`（Linux amd64 / arm64、macOS amd64 / arm64、Windows amd64），由 Hub 按节点平台下发；前端已嵌入 `fdhub` 二进制。

## 发布与安装

发布由唯一 workflow `.github/workflows/release.yml` 完成：推送 `v*` tag 触发（也可在 Actions 手动 `workflow_dispatch` 指定已有 tag 补发）：

```bash
git tag v0.1.11 && git push origin v0.1.11
```

门禁全部通过后，流水线产出 Linux musl 静态 `fdhub`（amd64 / arm64）、全平台 `fdnode`（Linux / macOS / Windows）、GHCR 多架构 Hub 镜像，以及 GitHub Release。Release 附件共 10 个：`fdhub-linux-amd64`、`fdhub-linux-arm64`、`fdnode-linux-amd64`、`fdnode-linux-arm64`、`fdnode-darwin-amd64`、`fdnode-darwin-arm64`、`fdnode-windows-amd64.exe`、`install.sh`、`install.ps1`、`SHA256SUMS`。

安装节点（Linux / macOS amd64 / arm64）：从 Hub 下载与 Hub 同版本的 `fdnode`，校验 SHA256，并在传入 `FDJOIN_TOKEN` 时自动注册并启动用户级常驻服务（Linux systemd user / macOS LaunchAgent）：

```bash
curl -fsSL http://<hub>:8080/install.sh | FDHUB_URL=http://<hub>:8080 FDJOIN_TOKEN=<令牌> FDNODE_NAME=<节点名> sh
```

Windows（amd64）在 PowerShell 中运行 Hub 提供的一键脚本，下载与 Hub 同版本的 `fdnode.exe`、校验 SHA256、安装到用户 PATH 并按需注册登录计划任务：

```powershell
$env:FDHUB_URL="http://<hub>:8080"; $env:FDJOIN_TOKEN="<令牌>"; $env:FDNODE_NAME="<节点名>"; iwr -useb http://<hub>:8080/install.ps1 | iex
```

也可手动下载 `http://<hub>:8080/api/node-binary?platform=windows&arch=amd64`（或 Release 的 `fdnode-windows-amd64.exe`），保存为 `fdnode.exe` 后启动。

安装脚本只负责首次下载、校验、安装与本地自动启动；节点启动后会在心跳中比对 Hub 版本，发现新版本时自行下载、校验、替换二进制并重启。可用环境变量：`FDNODE_NAME`、`FDNODE_DATA_DIR`、`FDNODE_WORK_DIR`（未设置时默认 `${FDNODE_DATA_DIR}/work`）、`FDHUB_URL`、`FDJOIN_TOKEN`（仅首次接入需要，之后节点凭本地密钥签名重连）、`FOUNDRY_INSTALL_DIR`（root 默认 `/usr/local/bin`，普通用户默认 `~/.local/bin`，保证节点可自行替换二进制）；容器或自定义托管可设 `FDNODE_SERVICE=none` 跳过服务注册。Hub 通过 `GET /api/node-binary` 与 `GET /api/node-binary.sha256` 提供二进制与校验值，`GET /install.sh` / `GET /install.ps1` 提供 Linux / macOS 与 Windows 安装脚本。

Git 平台支持跳转 GitHub / GitLab 官方 OAuth 授权并自动保存加密 Token。使用前在 Hub 环境变量中配置对应 OAuth App：

- GitHub OAuth App：`FDGITHUB_CLIENT_ID`、`FDGITHUB_CLIENT_SECRET`，回调地址填 `http(s)://<hub>/api/git-platforms/oauth/callback`
- GitLab Application：`FDGITLAB_CLIENT_ID`、`FDGITLAB_CLIENT_SECRET`，回调地址同上，scope 勾选 `api`

未配置时仍可在页面手动填写 Personal Access Token。

## CI 触发

- 本地日常守卫：`mise run ci`，逐项记录命令、阈值与实际值。
- 远端唯一流水线：`.github/workflows/release.yml`，仅 `v*` tag 与手动 `workflow_dispatch` 触发；PR / main 推送不触发远端流水线。
- 门禁 job（`gate-static` / `gate-web` / `gate-coverage`）的步骤名逐项对应 `mise.toml [tasks.ci].depends`；CI 直接调用 cargo / bun / 脚本，不安装也不调用 mise；任一失败，构建、镜像与 Release 全部跳过。
- `scripts/check.sh` 覆盖 C1 / C2 / C4 与 C7–C11（发布流水线策略、Rust 组件、`gh --json` 字段真实性、前端单点构建、硬阻断）及负向自测。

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
