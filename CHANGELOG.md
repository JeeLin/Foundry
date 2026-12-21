# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.0] - 2026-12-21

### Added
- Web shell with login, first-run password setup, setup guide, token renewal, logout confirmation, command palette, shortcuts, notifications, audit, settings, and Agent registry skeletons.
- Rust Hub with SQLite initialization, single-user password session APIs, health endpoint, and embedded static web assets.
- Docker image definition that packages prebuilt Hub artifacts and exposes port 8002.
- Repository quality gates for Rust, frontend, coverage, policy checks, and CI.

### Changed
- Local frontend dev and Docker defaults now use port 8002; `FDHUB_BIND` and `VITE_PORT` can override the defaults.
- Frontend UI follows `docs/design-prototype-final/index.html` as the source of truth for layout and interaction skeletons.

### Removed
- `packages/web/dev-hub.config.json` and its obsolete bind indirection.
