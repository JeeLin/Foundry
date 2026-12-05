# Node 自动更新：进程模型与原子替换

本文记录 v0.9.0 的 node 自动更新实现。代码事实以 `crates/node/src/update.rs`
和 `crates/node/src/main.rs` 为准；里程碑文档里的历史名 `fsnode` /
`FDNODE_WORKER` 是当前分叉变量，实际二进制名是 `fdnode`，变量是
`FDNODE_WORKER=1`。

## 分层

- `node::update` 承载所有可测逻辑：纯决策函数使用真实输入返回结果，文件
  系统原语使用真实 tempdir 测试；进程副作用不放在此模块。
- `main.rs` 只做进程编排：`spawn` / `wait` / `sleep` / 轮询 / 退出码映射，
  全部位于 `#[cfg(not(test))]` 下。`cargo test` 的 bin test harness 中
  `cfg(test)=true`，这些胶水不进入行覆盖率；所有判断都调用 `node::update`
  中已测过的纯函数。

## supervisor / worker 进程模型

```
systemd / launchd / schtasks
        │ 拉起同一个 fdnode 二进制（默认模式，不带子命令）
        ▼
   supervisor ──spawn(FDNODE_WORKER=1)──▶ worker
        │ wait                              │
        │                                   ├─ 连 Hub、握手、心跳、会话
        │                                   ├─ 收到 UpdateRequest：
        │                                   │  下载 → SHA256 → 写 update-state.json
        │                                   │  → 以 99 退出
        │ ◀──────────── exit code ──────────┘
        ├─ 非 99：同码退出，交给服务管理器按 Restart=on-failure 重启
        └─ 99：读 state → 原子替换 → spawn 新版 worker → 轮询本地 health
                 ├─ committed：继续监督这个新版 worker（连续失败计数清零）
                 └─ 超时 / 替换后 spawn 失败：
                      写 rolling_back → 恢复旧二进制 → 按连续失败预算决定
                      ├─ 未耗尽：拉起旧 worker、phase 停在 rolled_back、继续监督
                      └─ 耗尽（UPDATE_MAX_CONSECUTIVE_FAILURES=3）：
                         mark_failed（phase=failed）→ 失败退出
```

`join` 与 `scan` 子命令是单人的一次性 CLI 流程，不进入 supervisor 分叉。

### 分叉契约

- `FDNODE_WORKER=1`：worker 模式，执行原 `run_default_session` 的常驻会话。
- 未设置或不是 `"1"`：supervisor 模式，默认由服务定义拉起。
- worker 继承 `FDNODE_KEY`，因此 `hub.json` 派生路径与密钥文件一致。

服务定义无需改造交换二进制：`scripts/install.sh` 的 systemd `ExecStart`、
launchd `ProgramArguments` 以及 `scripts/install.ps1` 的 `schtasks /tr` 都
指向同一个已安装的可执行文件。supervisor 替换的是磁盘上的这个文件；下次
服务重启仍是同一路径。

### `NODE_UPDATE_EXIT_CODE = 99` 契约

worker 成功暂存并校验新二进制后，把 `NodeError::UpdateStaged` 交给 main，
main 以协议常量 `NODE_UPDATE_EXIT_CODE`（实测值 99）退出。supervisor 用
`update::supervisor_action(code)` 判断：99 表示“替换”，其它码原样透传。
该常量是双方唯一口径，避免各端硬编码不同数字。

## 状态与信号

`update-state.json` 位于现役二进制同目录，字段由 `UpdateStateFile` 定义。
12 个阶段含义：

| 阶段 | 含义 |
| --- | --- |
| `idle` | 无更新在进行 |
| `downloading` | worker 正在下载新二进制 |
| `verifying` | worker 正在计算并比对 SHA256 |
| `replacing` | supervisor 已把新版移到现役路径 |
| `restarting` | 新版 worker 正在启动 |
| `error` | worker 侧可恢复错误 |
| `requested` | worker 已写好 state，请求 supervisor 替换 |
| `starting_new` | supervisor 正在启动新版 worker |
| `committed` | 新版通过本地健康检查，更新完成 |
| `rolling_back` | 健康检查失败，正在恢复旧版 |
| `rolled_back` | 旧版已恢复 |
| `failed` | 连续失败到顶，更新终止 |

健康信号走**本地文件通路**：新 worker 在 hello ack 成功后，如果 state 处于
更新中阶段（`requested` / `starting_new` / `replacing` / `restarting`），调用
`update::commit_state` 把本地 state 写成 `committed`。supervisor 轮询同一个
文件，最多 `HEALTH_MAX_ATTEMPTS = 30` 次，每次间隔
`HEALTH_POLL_INTERVAL = 500ms`。

`Command::UpdateStatus` 是 Hub-facing 的 WS 帧投影：新 worker 在本地 commit
成功后另发一帧 `phase=committed`。`run_node_session` 不代发该帧，因此不存在
重复发送。Hub 不能作为健康判据——本地文件才是 supervisor 的判据。

下发方向：`UpdateRequest` 走**心跳响应命令**——`handle_heartbeat` 判定版本落后
且节流通过后返回 `Some(Command::UpdateRequest{..})`，编码后随心跳回帧下发。
不引入独立 `SocketEvent` 变体；Hub 无入站端口、设备主动外联的契约不变。

## 统一原子替换与回滚

不按平台分叉，统一执行：

1. 再次校验 staged 文件的 SHA256。
2. `rename(<exe> → <exe>.old)`。
3. `rename(<exe>.next.tmp → <exe>)`。
4. 更新 state：`rollback_path=<exe>.old`、`phase=replacing`。

任一步失败，都把已经改名的 `<exe>.old` 恢复回 `<exe>`，不留半替换状态。
这个策略同时满足 Unix 与 Windows：Unix 上同目录 `rename` 是原子的；Windows
上运行中的 exe 可以被 `rename`，但不能被覆盖写入，因此“先改名旧文件、再把
新文件移入”不需要写 `cfg(windows)` 分叉，Linux 覆盖率测试也能覆盖全部替换
与回滚代码。

回滚路径先删除失败的现役 `<exe>`（不存在视为可恢复），再
`rename(<exe>.old → <exe>)`。回滚前显式写 `rolling_back`，恢复后写 `rolled_back`。
健康检查耗尽或替换后 spawn 失败时，supervisor 先写 `rolling_back`、恢复旧二进制，
再按连续失败预算（`UPDATE_MAX_CONSECUTIVE_FAILURES = 3`）决定：未耗尽则拉起旧
worker、停在 `rolled_back` 继续监督；耗尽则 `mark_failed`（`phase=failed`）并
以失败退出，让服务管理器按既有重启策略接管。计数在判据前递增：预算为 3 时，第 3
次连续失败即进入 `failed`，不再重试第 4 次。成功提交时连续失败计数清零。

## 测试边界

`node::update` 的单测使用 `std::process::id()` + 进程内 `AtomicU64` 生成唯一
tempdir；纯决策函数覆盖所有分支，文件系统原语覆盖成功、边界与失败回滚路径。
`main.rs` 的 `cfg(not(test))` 代码只要求编译通过和 C2 门禁通过。

端到端验证是**进程内调用各原语**的整链覆盖，不 spawn 真实两版本 `fdnode`
二进制（cov-gate `--all-targets` 并行下真实二进制会争 `target/debug/deps`
造成假失败）。两侧契约用协议常量钉死（`NODE_UPDATE_EXIT_CODE` /
`UpdatePhase::as_str` / `CAPABILITY_UPDATE`），断言逐字段核对而非只看形状。
须诚实标注：此覆盖**未跨真实进程边界**；supervisor/worker 编排在
`#[cfg(not(test))]` 下仅由编译与 C2 门禁守护，不进入行覆盖率。
