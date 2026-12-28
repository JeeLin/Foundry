#!/bin/sh
# 安装 fdnode：从当前 Foundry Hub 下载与 Hub 同版本的 node 二进制，
# 校验 SHA256，chmod +x 装进 PATH，最后真跑一次 `fdnode --version`。
# 带上 FDJOIN_TOKEN 时会注册用户级常驻服务（Linux systemd user / macOS launchd）。
# 后续由 fdnode 自己向 Hub 比对版本、下载校验并替换自身二进制后重启。
#
#   curl -fsSL http://<hub>:8080/install.sh | FDHUB_URL=http://<hub>:8080 FDJOIN_TOKEN=... sh
#
# 可覆盖：FDHUB_URL（必填）、FDJOIN_TOKEN、FDNODE_NAME、FDNODE_DATA_DIR、FDNODE_WORK_DIR、
#         FDNODE_SERVICE=auto|systemd|launchd|none、FOUNDRY_INSTALL_DIR（root 默认 /usr/local/bin，普通用户默认 ~/.local/bin）。
set -eu

base="${FDHUB_URL:-}"
[ -n "$base" ] || {
    echo "fdnode: FDHUB_URL is required (e.g. FDHUB_URL=http://127.0.0.1:8080)" >&2
    exit 1
}
base="$(printf '%s' "$base" | sed 's:/*$::')"

os=$(uname -s)
machine=$(uname -m)
case "$os:$machine" in
    Linux:x86_64|Linux:amd64) platform=linux; node_arch=amd64 ;;
    Linux:aarch64|Linux:arm64) platform=linux; node_arch=arm64 ;;
    Darwin:x86_64|Darwin:amd64) platform=darwin; node_arch=amd64 ;;
    Darwin:arm64|Darwin:aarch64) platform=darwin; node_arch=arm64 ;;
    *)
        echo "fdnode: unsupported platform $os/$machine; use the release binary for your system" >&2
        exit 1
        ;;
esac

for tool in curl awk; do
    command -v "$tool" >/dev/null 2>&1 || { echo "fdnode: $tool is required" >&2; exit 1; }
done

tmp=${TMPDIR:-/tmp}/fdnode-install.$$
mkdir -p "$tmp"
trap 'rm -rf "$tmp"' 0 HUP INT TERM

curl -fsSL "$base/api/node-binary?platform=$platform&arch=$node_arch" -o "$tmp/fdnode"
curl -fsSL "$base/api/node-binary.sha256?platform=$platform&arch=$node_arch" -o "$tmp/node-binary.sha256"

expected=$(awk '{print $1}' "$tmp/node-binary.sha256")
[ -n "$expected" ] || { echo "fdnode: empty checksum from Hub" >&2; exit 1; }
if command -v sha256sum >/dev/null 2>&1; then
    actual=$(sha256sum "$tmp/fdnode" | awk '{print $1}')
elif command -v shasum >/dev/null 2>&1; then
    actual=$(shasum -a 256 "$tmp/fdnode" | awk '{print $1}')
else
    echo "fdnode: need sha256sum or shasum to verify the download" >&2
    exit 1
fi
[ "$actual" = "$expected" ] || {
    echo "fdnode: checksum mismatch for the Hub-provided binary" >&2
    exit 1
}
chmod 0755 "$tmp/fdnode"

if [ -n "${FOUNDRY_INSTALL_DIR:-}" ]; then
    install_dir="$FOUNDRY_INSTALL_DIR"
elif [ "$(id -u)" = "0" ]; then
    install_dir=/usr/local/bin
else
    install_dir="${HOME:?HOME is required when FOUNDRY_INSTALL_DIR is unset}/.local/bin"
fi
target="$install_dir/fdnode"
staged="$install_dir/.fdnode.new.$$"
mkdir -p "$install_dir" 2>/dev/null || true
if [ -w "$install_dir" ]; then
    cp "$tmp/fdnode" "$staged"
    chmod 0755 "$staged"
    mv -f "$staged" "$target"
elif command -v sudo >/dev/null 2>&1; then
    sudo mkdir -p "$install_dir"
    sudo cp "$tmp/fdnode" "$staged"
    sudo chmod 0755 "$staged"
    sudo mv -f "$staged" "$target"
    echo "fdnode: warning: $install_dir is not writable by $(id -un); fdnode cannot self-upgrade in place" >&2
else
    echo "fdnode: $install_dir is not writable and sudo is missing; set FOUNDRY_INSTALL_DIR" >&2
    exit 1
fi

"$target" --version
echo "fdnode installed to $target"
case ":$PATH:" in
    *":$install_dir:"*) ;;
    *) echo "note: add $install_dir to PATH to run fdnode directly" ;;
esac

quote_systemd() {
    printf '"%s"' "$(printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g; s/%/%%/g')"
}

xml_escape() {
    printf '%s' "$1" | sed 's/&/\&amp;/g; s/</\&lt;/g; s/>/\&gt;/g'
}

service_mode="${FDNODE_SERVICE:-auto}"
case "$service_mode" in
    auto|systemd|launchd|none) ;;
    *)
        echo "fdnode: FDNODE_SERVICE must be auto, systemd, launchd or none (got '$service_mode')" >&2
        exit 1
        ;;
esac
if [ "$service_mode" = "auto" ]; then
    if [ "$platform" = "linux" ] && command -v systemctl >/dev/null 2>&1; then
        service_mode=systemd
    elif [ "$platform" = "darwin" ] && command -v launchctl >/dev/null 2>&1; then
        service_mode=launchd
    else
        service_mode=none
    fi
fi
if [ "$service_mode" = "systemd" ] && [ "$platform" != "linux" ]; then
    echo "fdnode: systemd is only available on Linux; skipping service registration" >&2
    service_mode=none
elif [ "$service_mode" = "launchd" ] && [ "$platform" != "darwin" ]; then
    echo "fdnode: launchd is only available on macOS; skipping service registration" >&2
    service_mode=none
fi
data_dir="${FDNODE_DATA_DIR:-$HOME/.local/share/foundry/node}"
case "$data_dir" in
    /*) ;;
    *) data_dir="$(pwd)/$data_dir" ;;
esac
if [ "$service_mode" != "none" ] && [ -z "${FDJOIN_TOKEN:-}" ] && [ ! -f "$data_dir/node.key" ]; then
    echo "fdnode: FDJOIN_TOKEN not set; skipping service registration"
    service_mode=none
fi
service_installed=0

if [ "$service_mode" = "systemd" ]; then
    mkdir -p "$data_dir"
    unit_dir="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
    mkdir -p "$unit_dir"
    unit_file="$unit_dir/fdnode.service"
    tmp_unit="$unit_file.tmp.$$"
    {
        echo "[Unit]"
        echo "Description=Foundry node (fdnode)"
        echo "After=network-online.target"
        echo ""
        echo "[Service]"
        echo "Type=simple"
        echo "ExecStart=$(quote_systemd "$target")"
        echo "Environment=$(quote_systemd "FDHUB_URL=$base")"
        if [ -n "${FDJOIN_TOKEN:-}" ]; then
            echo "Environment=$(quote_systemd "FDJOIN_TOKEN=$FDJOIN_TOKEN")"
        fi
        echo "Environment=$(quote_systemd "FDNODE_NAME=${FDNODE_NAME:-$(hostname)}")"
        echo "Environment=$(quote_systemd "FDNODE_DATA_DIR=$data_dir")"
        if [ -n "${FDNODE_WORK_DIR:-}" ]; then
            echo "Environment=$(quote_systemd "FDNODE_WORK_DIR=$FDNODE_WORK_DIR")"
        fi
        echo "Restart=always"
        echo "RestartSec=3"
        echo ""
        echo "[Install]"
        echo "WantedBy=default.target"
    } > "$tmp_unit"
    chmod 0600 "$tmp_unit"
    mv -f "$tmp_unit" "$unit_file"
    if systemctl --user daemon-reload >/dev/null 2>&1 && systemctl --user enable fdnode.service >/dev/null 2>&1 && systemctl --user restart fdnode.service >/dev/null 2>&1; then
        service_installed=1
        echo "fdnode service installed and started (systemd user unit: $unit_file)"
        echo "tip: run 'loginctl enable-linger $USER' to keep it running after logout"
    else
        echo "fdnode: wrote $unit_file but systemctl --user could not start it; run manually:" >&2
        echo "  systemctl --user daemon-reload && systemctl --user enable --now fdnode.service" >&2
    fi
elif [ "$service_mode" = "launchd" ]; then
    mkdir -p "$data_dir"
    launch_dir="$HOME/Library/LaunchAgents"
    mkdir -p "$launch_dir"
    plist="$launch_dir/com.foundry.fdnode.plist"
    tmp_plist="$plist.tmp.$$"
    {
        echo '<?xml version="1.0" encoding="UTF-8"?>'
        echo '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">'
        echo '<plist version="1.0">'
        echo '<dict>'
        echo '  <key>Label</key><string>com.foundry.fdnode</string>'
        echo '  <key>ProgramArguments</key>'
        echo "  <array><string>$(xml_escape "$target")</string></array>"
        echo '  <key>EnvironmentVariables</key>'
        echo '  <dict>'
        echo "    <key>FDHUB_URL</key><string>$(xml_escape "$base")</string>"
        if [ -n "${FDJOIN_TOKEN:-}" ]; then
            echo "    <key>FDJOIN_TOKEN</key><string>$(xml_escape "$FDJOIN_TOKEN")</string>"
        fi
        echo "    <key>FDNODE_NAME</key><string>$(xml_escape "${FDNODE_NAME:-$(hostname)}")</string>"
        echo "    <key>FDNODE_DATA_DIR</key><string>$(xml_escape "$data_dir")</string>"
        if [ -n "${FDNODE_WORK_DIR:-}" ]; then
            echo "    <key>FDNODE_WORK_DIR</key><string>$(xml_escape "$FDNODE_WORK_DIR")</string>"
        fi
        echo '  </dict>'
        echo '  <key>RunAtLoad</key><true/>'
        echo '  <key>KeepAlive</key><true/>'
        echo "  <key>StandardOutPath</key><string>$(xml_escape "$data_dir/fdnode.log")</string>"
        echo "  <key>StandardErrorPath</key><string>$(xml_escape "$data_dir/fdnode.log")</string>"
        echo '</dict>'
        echo '</plist>'
    } > "$tmp_plist"
    chmod 0600 "$tmp_plist"
    mv -f "$tmp_plist" "$plist"
    uid=$(id -u)
    launchctl bootout "gui/$uid/com.foundry.fdnode" >/dev/null 2>&1 || true
    if launchctl bootstrap "gui/$uid" "$plist" >/dev/null 2>&1; then
        service_installed=1
        echo "fdnode service installed and started (launchd agent: $plist)"
    else
        echo "fdnode: wrote $plist but launchctl could not start it; load manually:" >&2
        echo "  launchctl bootstrap gui/$uid $plist" >&2
    fi
fi

if [ "$service_installed" = "1" ]; then
    echo "the service keeps running; fdnode upgrades itself when the Hub has a new version"
else
    echo "start it with: FDHUB_URL=$base FDJOIN_TOKEN=... FDNODE_DATA_DIR=data/node $target"
fi
