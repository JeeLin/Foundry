#!/usr/bin/env bash
# scripts/build-node-bins.sh
# 交叉编译全部平台二进制，输出到 dist/node-binaries/{os}/{arch}/。
#
# 用法：
#   ./scripts/build-node-bins.sh              # 编译全部平台
#   ./scripts/build-node-bins.sh linux        # 只编译 Linux
#   ./scripts/build-node-bins.sh linux/amd64  # 只编译指定平台
#
# 平台集合与 .github/workflows/release.yml 的 6 个发布目标一致：
#   fdhub: linux/amd64, linux/arm64 (musl)
#   fsnode: linux/amd64, linux/arm64 (musl), windows/amd64, darwin/arm64

set -euo pipefail

OUT_DIR="dist/node-binaries"

# {rust_target} → {os}/{arch}
declare -A PLATFORMS=(
    ["x86_64-unknown-linux-musl"]="linux/amd64"
    ["aarch64-unknown-linux-musl"]="linux/arm64"
    ["x86_64-pc-windows-msvc"]="windows/amd64"
    ["aarch64-apple-darwin"]="darwin/arm64"
)

# fdhub 只随 Linux musl 镜像发布；桌面平台只需 fsnode。
declare -A WITH_HUB=(
    ["x86_64-unknown-linux-musl"]="1"
    ["aarch64-unknown-linux-musl"]="1"
)

filter="${1:-}"

for rust_target in "${!PLATFORMS[@]}"; do
    os_arch="${PLATFORMS[$rust_target]}"

    if [ -n "$filter" ]; then
        case "$filter" in
            */*)
                [ "$os_arch" != "$filter" ] && continue
                ;;
            *)
                os_part="${os_arch%%/*}"
                [ "$os_part" != "$filter" ] && continue
                ;;
        esac
    fi

    echo "═══ Building for $rust_target → $os_arch ═══"

    # 与 release.yml 一致：musl 目标静态、非 PIE，避免带 interpreter 的
    # 产物在目标机器上段错误。
    if [[ "$rust_target" == *"-musl" ]]; then
        export RUSTFLAGS="-C relocation-model=static -C link-arg=-no-pie"
        export CARGO_TARGET_$(echo "$rust_target" | tr 'a-z-' 'A-Z_')_LINKER=musl-gcc
    else
        unset RUSTFLAGS
    fi

    cargo build --release --bin fsnode --target "$rust_target"

    mkdir -p "$OUT_DIR/$os_arch"
    src="target/$rust_target/release/fsnode"
    dst="$OUT_DIR/$os_arch/fsnode"
    if [[ "$rust_target" == *"windows"* ]]; then
        src="${src}.exe"
        dst="${dst}.exe"
    fi
    cp "$src" "$dst"
    chmod +x "$dst"
    size=$(du -h "$dst" | cut -f1)
    echo "  → $dst ($size)"

    if [ "${WITH_HUB[$rust_target]:-}" = "1" ]; then
        cargo build --release --bin fdhub --target "$rust_target"
        cp "target/$rust_target/release/fdhub" "$OUT_DIR/$os_arch/fdhub"
        chmod +x "$OUT_DIR/$os_arch/fdhub"
        size=$(du -h "$OUT_DIR/$os_arch/fdhub" | cut -f1)
        echo "  → $OUT_DIR/$os_arch/fdhub ($size)"
    fi
done

echo ""
echo "═══ All node binaries built ═══"
echo "Output: $OUT_DIR/"
find "$OUT_DIR" -type f \( -name 'fsnode*' -o -name 'fdhub' \) | sort
