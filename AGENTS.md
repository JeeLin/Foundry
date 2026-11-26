# AGENTS.md

只写「不读就会做错」的事。

## 当前状态（先认清，别按旧仓库的假设动手）

- 当前分支 `develop`，是从空根切出的**孤儿分支**（无父提交），唯一提交 `dd23c02 chore: start over on a clean root`。
- 仓库现在**只有 5 个文档**，没有任何代码、`Cargo.toml`、`mise.toml`、前端工程或构建脚本。
- 旧 `main` 完整保留，但它的文档、约束编号、目录结构、代码**一律不继承**——用户明确裁定。
- 现在实际存在的文件：

| 文件 | 作用 |
|---|---|
| `docs/ROADMAP.md` | 五阶段路线，每阶段的目标 / 能力 / 验收 / 不做什么 |
| `docs/architecture/stage0.md` | 阶段 0 后端技术设计（crate、ACP 投影、协议、SQLite、登录） |
| `docs/architecture/stage0-frontend.md` | 阶段 0 页面清单与数据契约 |
| `docs/architecture/design-language.md` | 设计语言占位，**未开始** |
| `docs/PRODUCT.md`、`docs/DEVELOPMENT.md` | 产品边界与里程碑规划 |

## 产品是什么

个人自托管的项目平台：设备装一次接入，页面上能看到设备 / agent 并对话，之后按项目派任务、看进度、接 git 平台。
主轴是**项目**，不是设备 / agent。基本原则：**易用好上手**，复杂度是敌人。

## 阶段 0 已拍板的决策（不要重新讨论，照做）

1. 节点主动外联；Hub 没有入站端口。
2. `agent` 只指 AI agent；设备进程叫 node，二进制 `afcli`。
3. 只接 ACP；不支持的 agent 不接入，不自己写适配器。
4. 不代装、不查安装环境、不自动升级；支持清单编译进二进制，随版本发布，不联网不更新。
5. 发现 = 扫描 + 手填 bin + 页面重新扫描；2s `initialize` 握手判三态（没找到 / 起不来 / 能用）。
6. Hub 不 spawn agent 进程，node 管生命周期。
7. 权限确认只在本机应答，绝不经 Hub 中转。
8. 不给 agent 提供 fs / terminal host capability。
9. 单用户：Web = 密码 + cookie；node = 密钥对 + 指纹；两套身份互不签发。
10. SQLite 开库设 `journal_mode=WAL` 和 `busy_timeout`。
11. 生产代码禁 `unwrap` / `expect` / `panic!` / 裸切片 / `let _ =` 吞错。非必要不使用 `panic` 等会直接退出的代码（测试断言除外）：错误要向上传递并给出可读原因，不能让进程直接退出。
12. 会话导入只用 `session/list` + `session/resume`，**不读 agent 私有数据库、不回放历史消息**。
13. 类型投影：字段名照抄 ACP、枚举不重命名、我们加的字段带 `af_` 前缀。
14. 深色、等宽、高信息密度、键盘优先；不编进度百分比、不做打字机、不做气泡头像。

下面两条是**写代码时就要遵守的约定**，虽然 `Cargo.toml` / 前端工程还不存在：
- 所有 Rust 依赖都收敛到根 `Cargo.toml` 的 `[workspace.dependencies]`：版本与来源只在根声明一次，子 crate 一律 `xxx.workspace = true`，不得在子 crate 里直接写版本号、git、path 或 source。
- 前端命令用 `bun`，不用 `npm run`。

## 流程要求（用户明确裁定，工具链还没建，建时照此配置）

- 每个里程碑、每一步都必须人工审核，无自动放行。
- 行覆盖率门槛 **100%**。
- `mise run ci` 要逐项记录命令 / 阈值 / 实际值，不能用聚合命令代替逐项记录。
