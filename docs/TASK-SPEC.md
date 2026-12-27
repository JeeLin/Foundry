# Foundry 会话步骤与任务规范

本文件定义 Foundry 产品托管会话的步骤与流程规则（设计拍板见 `docs/CONFIRMATIONS.md` §32）。

## 状态真相源

- Foundry 托管会话的步骤与流程状态以 **Hub DB** 为唯一真相源：明细在 `session_steps`（`title`、`status`、`started_at`、`finished_at`、`attempt`、`fd_detail`），摘要挂在会话行 `fd_flow` / `fd_step_current` / `fd_step_done` / `fd_step_total`。
- Foundry 不读取也不写入项目仓库里的 `.mdflow/` 文件，不反向修改任何外部流程文档。
- 边界：Foundry 自身仓库的开发流程若手动运行 `/mdflow` 技能，仍由 `.mdflow/milestones/` 驱动；与本产品托管会话互不影响。

## 步骤来源与状态投影

- 步骤状态来自 ACP 原生 `session/update` 的 `plan` 通知，经 node → Hub 签名上报写入 `session_steps`；字段名与 `pending` / `in_progress` / `completed` 枚举照抄 ACP，自加字段带 `fd_` 前缀。
- `fd_detail.history` 保存步骤每次重新进入 `in_progress` 前的起止时间，`attempt` 随重启递增；重复上报同状态保持幂等。
- 不支持 `plan` 的 agent 不显示步骤区，Foundry 不编造步骤或进度百分比；步骤进度只按已完成步数显示（如 `3 / 6`），时间轴只用真实起止时间。
- 会话可见状态统一为五态：`在跑` / `等你决定` / `待验收` / `已完成` / `失败`；收件箱收纳 `等你决定` + `待验收` + `失败`。

## Git 与工作区规则

- 「任务」即绑定项目的会话（`project_id`），不另建 `project_tasks` 表；项目只归档 / 恢复，不物理删除。
- 每个会话工作目录在 node 上固定：无项目为 `${FDNODE_WORK_DIR}/default/<session_id>/`；项目 Git 会话为独立 `git worktree`（`${FDNODE_WORK_DIR}/worktrees/<project_id>/<session_id>/`），基于创建时锁定的 `base_commit` 与独立分支 `fd/...`。
- 续跑 / resume 固定发往首次执行节点（节点粘性）；节点离线时提示并支持「换节点新建会话」，不静默漂移。
- 非「在跑」状态允许会话中途换模型与同节点换 agent：换模型优先 ACP `session/set_model` / `session/set_config_option` 热切换并保留进程与上下文，不支持时以新模型 env 重启并 `session/resume` 原 `agent_session_id`；换 agent 结束旧进程后在同一固定 `work_dir` 以新 agent `session/new`，注入摘要与最近几轮上下文续接，成功后清空旧 `session_steps` 与 `fd_step_*`；跨节点仍走「换节点新建会话」。切换期间通过 `fd_switch_state` 阻止并发切换。
- 合入方式按项目 `merge_strategy`（`pr_manual` / `pr_auto` / `local_merge`）执行；仅在已合并且 worktree 干净、无未推送 commit 时自动 `git worktree remove`。Git Token 不落 `.git/config`、不进 agent 环境变量、不出现在日志与审计明文里。
