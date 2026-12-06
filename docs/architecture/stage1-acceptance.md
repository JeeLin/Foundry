# 阶段 1 验收（v0.10.0）

## 覆盖边界（先说清没验到什么）

- Rust 端到端测试 `crates/hub/tests/stage1_e2e.rs` 走真实 Hub Router、SQLite 与 WebSocket ingress，
  **不启动真实 `fdnode` / agent 进程**，因此这是**进程内原语级**验证，不宣称跨设备进程或真实 ACP
  server 互通。真实设备互通后续阶段单独验。
- 前端 `packages/web/src/stage1-e2e.test.ts` 用 API fixture 驱动项目/任务 planner，验证输入生效与产出隔离，
  不伪装成浏览器跨后端联调。
- ACP 支持清单编译进二进制，CLI 启动配方以 `crates/node/src/lib.rs` 的 `ACP_SUPPORT_LIST` /
  `launch_args_for_bin` 为准；原生 `claude` CLI 不是 ACP server。

## e2e 命令与判据

| 命令 | 阈值 | 实际值记录位置 |
|---|---|---|
| `mise exec -- cargo test -p hub --test stage1_e2e` | 2 tests 全绿 | 终端输出 |
| `cd packages/web && bun run test --run src/stage1-e2e.test.ts` | 2 tests 全绿 | 终端输出 |
| `mise run cov-gate` | 行覆盖 100%（零 count 源码行 = 0） | cov-gate 输出 |
| `cd packages/web && bun run test --coverage` | statements/branches/functions/lines 全 100% | coverage 表 |
| `bash scripts/e2e-stage1-resume.sh` | 有 key 时 list/resume 成功；无 key 时如实写「不可执行 + 根因」，不记通过 | 脚本 stdout |

## DSH resume 补验条件

- 仅使用 `session/list` + `session/resume`，不读 agent 私有数据库、不回放历史消息为新的 prompt。
- 当前环境 `DEEPSEEK_API_KEY` 未配置；脚本输出「不可执行 + 根因：未配置 DEEPSEEK_API_KEY」并退出 0。
  该输出只说明环境不满足，**不是验收通过**。
- 在配置 key 的环境执行同一脚本，若 `session/list` 返回 sessionId 且 `session/resume` 不报 error/failed，
  才把 resume 项记为通过。

## ACP 最终清单

- `dsh`：`dsh --profile acp`
- `opencode`：`opencode acp`
- `claude-agent-acp`：空参数；原生 `claude` CLI 扫描时给出适配器安装提示，不误判为 ACP server。
- `gemini --acp`：启动配方未验证，不在第一批；验证前不写入支持清单。

## 重扫回归

| 情形 | 期望 |
|---|---|
| `dsh` / `opencode` | 以各自 ACP 参数 2s `initialize` 成功 |
| 原生 `claude` CLI | `AgentState::Missing` + 安装 `claude-agent-acp` 的可读提示，不出现裸 JSON 解析错误 |
| 旧版 fdnode | 设备表版本标注「建议升级」，不显示进度百分比 |
