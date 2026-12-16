#!/usr/bin/env bash
# Foundry fdnode 一键卸载（Linux / macOS）。镜像 install.sh 的落点清单逐项清理：
#   Linux   systemd user 服务 fdnode + ~/.config/systemd/user/fdnode.service
#   macOS   LaunchAgent com.foundry.fdnode + ~/Library/LaunchAgents/com.foundry.fdnode.plist
#   通用    默认根 ~/.fdnode（bin/fdnode、device.key、hub.json 等全部）；
#           FDNODE_HOME 是 bin 目录（与 install.sh 一致），其父目录即根目录
#
# 本地卸载只清本机文件，不删 Hub 设备记录：Hub 侧记录仍在，重新接入会复用同一
# 设备身份（或在页面上改名区分）。脚本不联网、不调用 Hub。
#
# 用法：
#   curl -fsSL "$HUB/uninstall.sh" | bash -s
#   bash uninstall.sh [--home <dir>]   # --home 仅供测试覆盖 FDHOME 解析
#
# 环境变量：FDNODE_HOME 指定 bin 目录（与 install.sh 一致），根目录为其父目录。
set -euo pipefail

HOME_OVERRIDE=''

die() {
  printf 'fdnode-uninstall: %s\n' "$*" >&2
  exit 1
}

usage() {
  cat <<'EOF'
用法: uninstall.sh [--home <dir>]
  --home  fdnode 根目录（默认 ~/.fdnode；--home 仅供测试覆盖根目录）
EOF
}

parse_args() {
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --home)
        [ "$#" -ge 2 ] || die '--home 缺少目录'
        HOME_OVERRIDE="$2"
        shift 2
        ;;
      -h|--help)
        usage
        exit 0
        ;;
      *) die "未知参数：$1" ;;
    esac
  done
}

fdnode_home() {
  if [ -n "$HOME_OVERRIDE" ]; then
    printf '%s' "$HOME_OVERRIDE"
  elif [ -n "${FDNODE_HOME:-}" ]; then
    # FDNODE_HOME 是 bin 目录（与 install.sh 的 ${FDNODE_HOME:-$HOME/.fdnode/bin} 一致），
    # 根目录为其父目录；若误把根目录本身写进 FDNODE_HOME，父目录逻辑仍只删其一层，
    # device.key/hub.json 在根目录下不会被误删路径之外的内容由下方守卫兜底。
    dirname -- "$FDNODE_HOME"
  else
    printf '%s/.fdnode' "$HOME"
  fi
}

assert_safe_root() {
  local root="$1"
  [ -n "$root" ] || die '拒绝卸载：fdnode 根目录为空'
  case "$root" in
    /|//) die "拒绝卸载：根目录不允许作为 fdnode 根目录：$root" ;;
  esac
  # 归一化尾随斜杠后比较：拒绝 $HOME 本身与文件系统根，--home / 同理被拒。
  local trimmed="${root%/}"
  [ -n "$trimmed" ] || die "拒绝卸载：根目录不允许作为 fdnode 根目录：$root"
  case "$trimmed" in
    /*) ;;
    *) die "拒绝卸载：fdnode 根目录必须是绝对路径：$root" ;;
  esac
  if [ -n "${HOME:-}" ] && [ "$trimmed" = "${HOME%/}" ]; then
    die "拒绝卸载：fdnode 根目录不能是用户主目录本身：$root"
  fi
  # 默认根必须是 ~/.fdnode；-HomeDir/--home 覆盖仅供测试，必须以 .fdnode 结尾的
  # 父目录链上取根时不强制，测试临时目录允许任意绝对路径（守卫目标是 / 与 $HOME）。
}

stop_systemd_service() {
  if command -v systemctl >/dev/null 2>&1; then
    # 服务不存在时 disable/stop 返回非零是正常清理路径，不算失败。
    systemctl --user stop fdnode.service >/dev/null 2>&1 || true
    systemctl --user disable fdnode.service >/dev/null 2>&1 || true
    rm -f -- "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/fdnode.service"
    systemctl --user daemon-reload >/dev/null 2>&1 || true
  fi
}

unload_launch_agent() {
  local plist="${HOME}/Library/LaunchAgents/com.foundry.fdnode.plist"
  if command -v launchctl >/dev/null 2>&1 && [ -f "$plist" ]; then
    launchctl unload "$plist" >/dev/null 2>&1 || true
  fi
  rm -f -- "$plist"
}

main() {
  parse_args "$@"
  local root
  root="$(fdnode_home)"
  assert_safe_root "$root"
  # 先停服务再删文件，避免删除后服务仍持有已删二进制继续报错重启（KeepAlive）。
  stop_systemd_service
  unload_launch_agent
  rm -rf -- "$root"
  printf 'fdnode 已卸载：%s（Hub 设备记录未删除，如需清理请在页面上处理）\n' "$root"
}

# Run main only when executed (file or stdin), not when sourced by tests.
_src="${BASH_SOURCE[0]:-}"
if [[ -z "$_src" || "$_src" == "$0" ]]; then
  main "$@"
fi
