# 缺陷池

当前里程碑之外、留到下个版本处理的 bug。由 `mdflow-planner` 在规划下一个里程碑时统一纳入（逐条原样写入新里程碑文档的 `## Bugs` 表，确认落盘后从此表删行）。

优先级语义见 `.mdflow` mdflow 契约「严重度分级」。

| 优先级 | 标题 | 来源 | 描述 |
|--------|------|------|------|
| 🟡 | `mise run cli` 不支持透传 fdcli 参数，无法用它执行 join 接入 | 用户反馈 | 用户执行 `mise run cli fdcli join --hub ws://124.222.106.241:3002 --token 46a6a27c…` 报错 `error: Found argument 'watch' which wasn't expected, or isn't valid in this context`（`USAGE: cargo watch [FLAGS] [OPTIONS]`）。根因：`mise.toml:46-48` `[tasks.cli]` 的 run 是 `cargo watch -w crates/node -w crates/identity -w crates/protocol -x 'run -p node --bin fdcli'`，cargo watch 不接受透传的 `fdcli join …` 参数；而该 task 的 description 写着 "Run the fdcli node process with the given arguments"，名实不符。绕过方式：直接用已编译的 `./target/debug/fdcli join --hub … --token …`。提出版本 v0.6.0；用户裁定加入缺陷池（下个版本）——v0.6.0 是纯前端设计里程碑，边界明确不碰工具链，修复点是 `mise.toml` 的 dev task 参数透传。 |
