# 缺陷池

当前里程碑之外、留到下个版本处理的 bug。由 `mdflow-planner` 在规划下一个里程碑时统一纳入（逐条原样写入新里程碑文档的 `## Bugs` 表，确认落盘后从此表删行）。

优先级语义见 `.mdflow` mdflow 契约「严重度分级」。

| 优先级 | 标题 | 来源 | 描述 |
|--------|------|------|------|
| P3 | node 缺卸载路径：无 uninstall.sh/ps1、页面无卸载入口、Hub 无删除设备接口 | 用户 2026-12-14 提问裁定：登记暂不做 | 安装落 `~/.fdnode/bin/fdnode`（或 `FDNODE_HOME`）、`~/.fdnode/device.key`、`hub.json`、Linux systemd user unit / macOS LaunchAgent / Windows schtasks 登录任务；卸载任意一项遗漏都会留下自启残留或孤儿设备记录。待做：`scripts/uninstall.sh` 与 `Uninstall-Fdnode`（镜像 install）、Hub 服务 `/uninstall.sh`、接入页卸载命令卡；本地卸载不删 Hub 设备记录（现仅改名接口 `/api/devices/{node_id}/name`，无删除设备接口），提示词需明示 |
