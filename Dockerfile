# syntax=docker/dockerfile:1
# Foundry Hub image: packages prebuilt artifacts only.
#
# CI flow:
# 1. build-frontend -> packages/web/dist
# 2. build binary -> dist/fdhub with embedded web assets
# 3. Docker image packages dist/fdhub; no Rust or Bun toolchain in runtime image.
#
# The Hub does not open inbound connections to devices. Nodes actively connect
# out to the Hub endpoint.
FROM alpine:3.21 AS bundle

WORKDIR /build

COPY dist/fdhub /build/fdhub

RUN chmod +x /build/fdhub

FROM alpine:3.21

RUN apk add --no-cache ca-certificates \
    && mkdir -p /app/data

WORKDIR /app

COPY --from=bundle /build/fdhub /app/fdhub

ENV FDHUB_BIND=0.0.0.0:8002
ENV FDHUB_DATA_DIR=/app/data

EXPOSE 8002

CMD ["/app/fdhub"]
