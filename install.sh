#!/bin/sh
# 安装 fdnode：从 GitHub Release 取「干净名」的静态二进制，校验 SHA256SUMS，
# chmod +x 装进 PATH，最后真跑一次 `fdnode --version` 证明它可直接执行。
#
#   curl -fsSL https://github.com/JeeLin/Foundry/releases/latest/download/install.sh | sh
#   curl -fsSL https://raw.githubusercontent.com/JeeLin/Foundry/main/install.sh | sh
#
# 可覆盖：FOUNDRY_VERSION=v0.1.11、FOUNDRY_REPO、FOUNDRY_INSTALL_DIR、FOUNDRY_BASE_URL（内网/离线镜像）。
# 仅支持 Linux amd64 / arm64（当前 fdnode 只跨 Linux 编译）。
set -eu

repo="${FOUNDRY_REPO:-JeeLin/Foundry}"
if [ "${FOUNDRY_VERSION:-latest}" = "latest" ]; then
    default_base="https://github.com/$repo/releases/latest/download"
else
    default_base="https://github.com/$repo/releases/download/${FOUNDRY_VERSION}"
fi
base="${FOUNDRY_BASE_URL:-$default_base}"

os=$(uname -s)
arch=$(uname -m)
case "$os:$arch" in
    Linux:x86_64 | Linux:amd64) asset=fdnode-linux-amd64 ;;
    Linux:aarch64 | Linux:arm64) asset=fdnode-linux-arm64 ;;
    *)
        echo "fdnode: unsupported platform $os/$arch; only Linux amd64/arm64 binaries are published" >&2
        exit 1
        ;;
esac

for tool in curl install awk; do
    command -v "$tool" >/dev/null 2>&1 || { echo "fdnode: $tool is required" >&2; exit 1; }
done

tmp=${TMPDIR:-/tmp}/fdnode-install.$$
mkdir -p "$tmp"
trap 'rm -rf "$tmp"' 0 HUP INT TERM
curl -fsSL "$base/SHA256SUMS" -o "$tmp/SHA256SUMS"
curl -fsSL "$base/$asset" -o "$tmp/$asset"
cd "$tmp"

# 只校验选中那一行：SUMS 里还有 fdhub 与另一架构的产物，别让本机没有的文件把 -c 弄红。
awk -v a="$asset" '$2 == a' SHA256SUMS > ONE.sha256
[ "$(wc -l < ONE.sha256 | tr -d ' ')" = 1 ] || {
    echo "fdnode: SHA256SUMS 里 $asset 的条目数不为 1" >&2
    exit 1
}
expected=$(awk '{print $1}' ONE.sha256)
if command -v sha256sum >/dev/null 2>&1; then
    actual=$(sha256sum "$asset" | awk '{print $1}')
elif command -v shasum >/dev/null 2>&1; then
    actual=$(shasum -a 256 "$asset" | awk '{print $1}')
else
    echo "fdnode: need sha256sum or shasum to verify the download" >&2
    exit 1
fi
[ "$actual" = "$expected" ] || {
    echo "fdnode: checksum mismatch for $asset" >&2
    exit 1
}

install_dir="${FOUNDRY_INSTALL_DIR:-/usr/local/bin}"
mkdir -p "$install_dir" 2>/dev/null || true
if [ -w "$install_dir" ]; then
    install -m 0755 "$asset" "$install_dir/fdnode"
elif command -v sudo >/dev/null 2>&1; then
    sudo mkdir -p "$install_dir"
    sudo install -m 0755 "$asset" "$install_dir/fdnode"
else
    echo "fdnode: $install_dir is not writable and sudo is missing; set FOUNDRY_INSTALL_DIR" >&2
    exit 1
fi

# 不是只 chmod：真的执行一次，动态链/glibc/PIE 问题会在这里当场暴露。
"$install_dir/fdnode" --version
echo "fdnode installed to $install_dir/fdnode"
echo "start it with: FDJOIN_TOKEN=... FDHUB_URL=http://<hub>:8080 fdnode"
