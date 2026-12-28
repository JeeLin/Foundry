#!/bin/sh
# 安装 fdnode：从当前 Foundry Hub 下载与 Hub 同版本的 node 二进制，
# 校验 SHA256，chmod +x 装进 PATH，最后真跑一次 `fdnode --version`。
#
#   curl -fsSL http://<hub>:8080/install.sh | FDHUB_URL=http://<hub>:8080 sh
#
# 可覆盖：FDHUB_URL（必填）、FOUNDRY_INSTALL_DIR（默认 /usr/local/bin）。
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

for tool in curl install awk; do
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

install_dir="${FOUNDRY_INSTALL_DIR:-/usr/local/bin}"
mkdir -p "$install_dir" 2>/dev/null || true
if [ -w "$install_dir" ]; then
    install -m 0755 "$tmp/fdnode" "$install_dir/fdnode"
elif command -v sudo >/dev/null 2>&1; then
    sudo mkdir -p "$install_dir"
    sudo install -m 0755 "$tmp/fdnode" "$install_dir/fdnode"
else
    echo "fdnode: $install_dir is not writable and sudo is missing; set FOUNDRY_INSTALL_DIR" >&2
    exit 1
fi

"$install_dir/fdnode" --version
echo "fdnode installed to $install_dir/fdnode"
echo "start it with: FDHUB_URL=$base FDJOIN_TOKEN=... $install_dir/fdnode"
