#!/usr/bin/env bash
# Foundry fdnode 一键安装（Linux / macOS）。
#
# 从当前 Hub 下载 node 二进制，校验 X-SHA256，join 后注册 user 级服务。
# Hub 是唯一的二进制来源；脚本不含任何 GitHub / 外部 releases fallback。
#
# 用法：
#   curl -fsSL "$HUB/install.sh" | bash -s -- --hub "$HUB" --token "$TOKEN"
#   bash install.sh --hub http://127.0.0.1:8080 --token <t> [--os linux --arch amd64]
#
# 测试钩子：把本文件 source 进 bash 后覆盖 curl / uname / join_device /
# register_service 等函数，再调用 main；直接执行时自动 main "$@"。
set -euo pipefail

HUB_URL=''
TOKEN=''
TARGET_OS=''
TARGET_ARCH=''
DETECTED_OS=''
DETECTED_ARCH=''

die() {
  printf 'fdnode-install: %s\n' "$*" >&2
  exit 1
}

usage() {
  cat <<'EOF'
用法: install.sh --hub <hub-http-url> --token <join-token> [--os <os>] [--arch <arch>]
  --hub     Hub 的 HTTP(S) 地址（也接受页面使用的 ws:// / wss://）
  --token   页面生成的一次性 join token
  --os/--arch 仅用于测试覆盖；默认按 uname 探测
EOF
}

parse_args() {
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --hub)
        [ "$#" -ge 2 ] || die '--hub 缺少 Hub 地址'
        HUB_URL="$2"
        shift 2
        ;;
      --token)
        [ "$#" -ge 2 ] || die '--token 缺少 join token'
        TOKEN="$2"
        shift 2
        ;;
      --os)
        [ "$#" -ge 2 ] || die '--os 缺少操作系统'
        TARGET_OS="$2"
        shift 2
        ;;
      --arch)
        [ "$#" -ge 2 ] || die '--arch 缺少架构'
        TARGET_ARCH="$2"
        shift 2
        ;;
      -h|--help)
        usage
        exit 0
        ;;
      *)
        die "未知参数：$1；用 --help 查看用法"
        ;;
    esac
  done
  [ -n "$HUB_URL" ] || die '缺少必填参数 --hub <hub-http-url>'
  [ -n "$TOKEN" ] || die '缺少必填参数 --token <join-token>'
}

# 页面给的是 ws(s)://；安装脚本用 http(s):// 访问 Hub 的静态资源和下载端点。
http_base() {
  local hub="$1"
  case "$hub" in
    */) hub="${hub%/}" ;;
  esac
  case "$hub" in
    http://*|https://*) printf '%s' "$hub" ;;
    ws://*) printf 'http://%s' "${hub#ws://}" ;;
    wss://*) printf 'https://%s' "${hub#wss://}" ;;
    *) die "Hub 地址必须是 http://、https://、ws:// 或 wss://，收到：$hub" ;;
  esac
}

# fdnode 的 join 把 --hub 原样交给 websocket 客户端（无内部协议转换），
# 所以这里显式还原成 ws(s)://；join 会把该地址写入 hub.json 供后续 run 使用。
ws_url() {
  case "$1" in
    http://*) printf 'ws://%s' "${1#http://}" ;;
    https://*) printf 'wss://%s' "${1#https://}" ;;
    ws://*|wss://*) printf '%s' "$1" ;;
    *) die "Hub 地址必须是 http://、https://、ws:// 或 wss://，收到：$1" ;;
  esac
}

detect_target() {
  local kernel machine
  kernel="$(uname -s)" || die '无法探测操作系统：uname -s 失败'
  machine="$(uname -m)" || die '无法探测 CPU 架构：uname -m 失败'
  case "$kernel/$machine" in
    Linux/x86_64) DETECTED_OS='linux'; DETECTED_ARCH='amd64' ;;
    Linux/aarch64|Linux/arm64) DETECTED_OS='linux'; DETECTED_ARCH='arm64' ;;
    Darwin/x86_64) DETECTED_OS='darwin'; DETECTED_ARCH='amd64' ;;
    Darwin/arm64) DETECTED_OS='darwin'; DETECTED_ARCH='arm64' ;;
    *) die "不支持的平台：$kernel/$machine；请用 --os 与 --arch 指定目标" ;;
  esac
}

resolve_target() {
  if [ -z "$TARGET_OS" ] || [ -z "$TARGET_ARCH" ]; then
    detect_target
    TARGET_OS="${TARGET_OS:-$DETECTED_OS}"
    TARGET_ARCH="${TARGET_ARCH:-$DETECTED_ARCH}"
  fi
  case "$TARGET_OS" in
    linux|darwin|windows) ;;
    *) die "不支持的 os：$TARGET_OS（允许 linux|darwin|windows）" ;;
  esac
  case "$TARGET_ARCH" in
    amd64|arm64|armv7) ;;
    *) die "不支持的 arch：$TARGET_ARCH（允许 amd64|arm64|armv7）" ;;
  esac
  if [ "$TARGET_OS" = 'windows' ]; then
    die 'Windows 请使用 install.ps1；install.sh 只支持 Linux/macOS'
  fi
}

compute_sha256() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | cut -d' ' -f1
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | cut -d' ' -f1
  else
    die '找不到 sha256sum 或 shasum，无法校验下载的二进制'
  fi
}

# 下载到临时文件并校验 Hub 响应头；任何失败都删掉临时文件再报错。
download_and_verify() {
  local base="$1"
  local url="${base}/api/node-binary?os=${TARGET_OS}&arch=${TARGET_ARCH}"
  local tmp header expected actual
  tmp="$(mktemp "${TMPDIR:-/tmp}/fdnode.XXXXXX")" || die '无法创建临时文件，请检查 TMPDIR'
  header="${tmp}.headers"
  if ! curl -fsS -D "$header" -o "$tmp" "$url"; then
    rm -f -- "$tmp" "$header"
    die "下载 fdnode 失败：$url；请检查 Hub 地址与 /api/node-binary 是否可用"
  fi
  if ! expected="$(grep -i '^x-sha256:' "$header" | tail -n 1 | cut -d: -f2 | tr -d '\r[:space:]')"; then
    rm -f -- "$tmp" "$header"
    die 'Hub 响应缺少 X-SHA256 头，拒绝执行未校验的二进制'
  fi
  rm -f -- "$header"
  expected="${expected,,}"
  if [[ ! "$expected" =~ ^[0-9a-f]{64}$ ]]; then
    rm -f -- "$tmp"
    die "Hub 返回的 X-SHA256 不是 64 位十六进制摘要：$expected"
  fi
  actual="$(compute_sha256 "$tmp")"
  if [ "$actual" != "$expected" ]; then
    rm -f -- "$tmp"
    die "SHA256 校验失败：期望 $expected，实际 $actual；已删除临时文件"
  fi
  printf '%s' "$tmp"
}

install_binary() {
  local downloaded="$1"
  local bin_dir="${FDNODE_HOME:-$HOME/.fdnode/bin}"
  mkdir -p "$bin_dir" || die "无法创建安装目录：$bin_dir"
  local bin="${bin_dir}/fdnode"
  mv -f -- "$downloaded" "$bin" || die "无法把二进制写入：$bin"
  chmod +x "$bin" || die "无法给 $bin 加执行权限"
  printf '%s' "$bin"
}

join_device() {
  local bin="$1" hub_ws="$2"
  "$bin" join --hub "$hub_ws" --token "$TOKEN" || die 'fdnode join 失败；请确认 Hub 可达且 token 未被使用'
}

ensure_systemd_user_bus() {
  command -v systemctl >/dev/null 2>&1 || die '未找到 systemctl，无法注册 fdnode 服务'
  local uid user runtime bus attempt
  uid="$(id -u)" || die '无法读取当前用户 uid'
  user="$(id -un)" || die '无法读取当前用户名'

  runtime="${XDG_RUNTIME_DIR:-}"
  if [ -z "$runtime" ] || [ ! -d "$runtime" ]; then
    runtime="/run/user/$uid"
    if [ -d "$runtime" ]; then
      export XDG_RUNTIME_DIR="$runtime"
    fi
  fi

  bus="${DBUS_SESSION_BUS_ADDRESS:-}"
  if [ -z "$bus" ] && [ -n "$runtime" ] && [ -S "$runtime/bus" ]; then
    export DBUS_SESSION_BUS_ADDRESS="unix:path=$runtime/bus"
  fi

  if systemctl --user daemon-reload >/dev/null 2>&1; then
    return 0
  fi

  printf '%s\n' 'fdnode-install: systemd --user 未就绪，尝试启用 linger 并启动 user manager' >&2
  if command -v loginctl >/dev/null 2>&1; then
    if ! loginctl enable-linger "$user" >/dev/null 2>&1; then
      printf '%s\n' "fdnode-install: loginctl enable-linger $user 失败（通常需要 root 或 polkit 授权）" >&2
    fi
  else
    printf '%s\n' 'fdnode-install: 未找到 loginctl，无法为当前用户启用 linger' >&2
  fi

  if systemctl start "user@${uid}.service" >/dev/null 2>&1; then
    if [ -z "$runtime" ] || [ ! -d "$runtime" ]; then
      runtime="/run/user/$uid"
    fi
    for attempt in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32 33 34 35 36 37 38 39 40 41 42 43 44 45 46 47 48 49 50; do
      if [ -S "$runtime/bus" ]; then
        export XDG_RUNTIME_DIR="$runtime"
        export DBUS_SESSION_BUS_ADDRESS="unix:path=$runtime/bus"
        if systemctl --user daemon-reload >/dev/null 2>&1; then
          return 0
        fi
        break
      fi
      sleep 0.1
    done
  fi

  die "无法连接 systemd --user：请执行 sudo loginctl enable-linger $user && sudo systemctl start user@${uid}.service 后重试安装"
}

register_service() {
  local bin="$1"
  case "$TARGET_OS" in
    linux)
      local unit="${HOME}/.config/systemd/user/fdnode.service"
      mkdir -p "$(dirname "$unit")" || die "无法创建 systemd 用户目录：$(dirname "$unit")"
      cat > "$unit" <<EOF
[Unit]
Description=Foundry fdnode node
After=network-online.target

[Service]
ExecStart=${bin}
Restart=on-failure

[Install]
WantedBy=default.target
EOF
      ensure_systemd_user_bus
      systemctl --user daemon-reload || die 'systemctl --user daemon-reload 失败'
      systemctl --user enable --now fdnode || die 'systemctl --user enable --now fdnode 失败'
      ;;
    darwin)
      local plist="${HOME}/Library/LaunchAgents/com.foundry.fdnode.plist"
      mkdir -p "$(dirname "$plist")" || die "无法创建 LaunchAgents 目录：$(dirname "$plist")"
      cat > "$plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist SYSTEM "file:///etc/XML/dtds/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>com.foundry.fdnode</string>
  <key>ProgramArguments</key>
  <array>
    <string>${bin}</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <true/>
</dict>
</plist>
EOF
      launchctl load "$plist" || die "launchctl load 失败：$plist"
      ;;
    *)
      die "无法为 os=$TARGET_OS 注册服务；install.sh 只支持 Linux/macOS"
      ;;
  esac
}

main() {
  parse_args "$@"
  local base hub_ws tmp bin
  base="$(http_base "$HUB_URL")"
  hub_ws="$(ws_url "$base")"
  resolve_target
  tmp="$(download_and_verify "$base")"
  bin="$(install_binary "$tmp")"
  join_device "$bin" "$hub_ws"
  register_service "$bin"
  printf 'fdnode 已安装：%s（已接入并注册 user 级服务）\n' "$bin"
}

# Run main only when executed (file or stdin), not when sourced by tests.
# Under `curl ... | bash -s`, BASH_SOURCE is empty (len 0), so `${BASH_SOURCE[0]}`
# would abort under `set -u`; the `:-` default keeps the stdin path working.
_src="${BASH_SOURCE[0]:-}"
if [[ -z "$_src" || "$_src" == "$0" ]]; then
  main "$@"
fi
