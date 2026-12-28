# syntax=docker/dockerfile:1
# Foundry Hub image: packages prebuilt artifacts only.
#
# CI flow:
# 1. gate-web -> packages/web/dist (uploaded as web-dist artifact)
# 2. build-binaries -> static musl fdhub / fdnode for linux/amd64 and linux/arm64
# 3. build-image -> dist/<arch>/fdhub with embedded web assets; pushes GHCR
# 4. Docker image packages dist/<arch>/fdhub + all dist/nodes/fdnode-*; no Rust or Bun toolchain in runtime image.
#
# The Hub does not open inbound connections to devices. Nodes actively connect
# out to the Hub endpoint.
ARG VERSION=dev
ARG TARGETARCH=amd64

FROM alpine:3.21 AS bundle

ARG TARGETARCH

WORKDIR /build

COPY dist/${TARGETARCH}/fdhub /build/fdhub
COPY dist/nodes /build/nodes

RUN chmod +x /build/fdhub /build/nodes/*

FROM alpine:3.21

ARG VERSION
LABEL org.opencontainers.image.title="Foundry Hub" \
      org.opencontainers.image.description="Foundry Hub: chat-first agent dispatch console" \
      org.opencontainers.image.version="${VERSION}" \
      org.opencontainers.image.licenses="Apache-2.0"

RUN apk add --no-cache ca-certificates \
    && mkdir -p /app/data

WORKDIR /app

COPY --from=bundle /build/fdhub /app/fdhub
COPY --from=bundle /build/nodes /app/nodes

ENV FDHUB_BIND=0.0.0.0:8080
ENV FDHUB_DATA_DIR=/app/data

EXPOSE 8080

CMD ["/app/fdhub"]
