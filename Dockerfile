# syntax=docker/dockerfile:1
# Foundry Hub 镜像：只打包 CI 预构建的产物。
#
# CI 流程：
# 1. build-frontend → packages/web/dist
# 2. build-binaries / build-desktop → fdhub + 6 个平台二进制
# 3. release.yml 把二进制归拢到 dist/node-binaries/
# 4. 本镜像把 Hub 二进制与 node 二进制目录一起打包；前端已由 include_dir!
#    编进 fdhub，无需在镜像里再放一份 dist。
#
# Hub 对外提供下载的方向始终是设备 → Hub GET /api/node-binary；
# 镜像不打开任何通往设备的入站连接，也没有一键式非回环开关。
FROM alpine:3.21 AS bundle

WORKDIR /build

COPY dist/fdhub /build/fdhub
COPY dist/node-binaries/ /build/node-binaries/

RUN chmod +x /build/fdhub \
    && find /build/node-binaries -type f \( -name 'fsnode' -o -name 'fsnode.exe' \) -exec chmod +x {} + \
    && find /build/node-binaries -type f -name 'fdhub' -exec chmod +x {} +

FROM alpine:3.21

RUN apk add --no-cache ca-certificates \
    && mkdir -p /app/data

WORKDIR /app

COPY --from=bundle /build/fdhub /app/fdhub
COPY --from=bundle /build/node-binaries/ /app/node-binaries/

# Hub 读此目录提供 GET /api/node-binary，缺文件时明确 404，不回退外部源。
ENV FD_NODE_BINARIES_DIR=/app/node-binaries
ENV FDHUB_DATA_DIR=/app/data

EXPOSE 8080

CMD ["/app/fdhub"]
