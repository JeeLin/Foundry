# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.15] - 2026-12-31

### Added
- Session file attachments as conversation input (5 MiB per file, 5 files per message, MIME allowlist, stored under `$FDHUB_DATA_DIR/attachments` and forwarded to the node as ACP `image` / `resource_link` content blocks).
- Session archive / restore and confirmed deletion; deletion requires the session to be archived first, is rejected while a session is running or waiting on a decision, and cleans Hub records, attachment files, resource grants and the node session directory.
- Built-in Foundry usage skill injected into every session so agents know the available capabilities and when to use them.
- Global resources (no environment) execute their SQL / SSH / S3 / SFTP / Redis connectors inside the Hub; environment-scoped resources keep using the node tunnel.
- Node activity timeline in the nodes page: command / session action kind, status, failure reason and timestamps.
- Custom context menu for key workspace areas; inputs and text selections keep the native browser menu.
- Node heartbeats report OS / architecture / hostname / fdnode version, `fdnode -V` includes commit hash, target triple and build time, and the node log viewer supports paging, copying and downloading.

### Fixed
- Hardened SQL workbench read-only checks (MSSQL `SELECT ... INTO`, read-only CTEs) and added typed decoding for PostgreSQL NUMERIC, MSSQL types and empty result column names; ClickHouse trailing semicolons / FORMAT and response size limits are enforced before buffering.
- Enforced SFTP download size limits, S3 pagination and custom endpoint path prefixes, SSH / SFTP host key verification, S3 / SQL streaming size caps, SQLite path handling, resource editing and workbench tab reconnection.
- Guided GitHub OAuth setup in-product, fixed `switch_agent requires fd_work_dir`, git-backed session failures and the missing resource edit entry.
- The left rail lists global resources once under a dedicated group instead of repeating them under every environment.
- Hub logs session status transitions (`session status changed`) across command results, permission decisions, merges and manual completion; the web composer shows an explicit uploading state while attachments upload; MSSQL result sets stream up to the 500-row cap instead of buffering everything first.

## [0.1.14] - 2026-12-30

### Added
- Real resource workbench over an outbound Hub-node WebSocket tunnel: SQL (MySQL / MariaDB / PostgreSQL / SQLite / ClickHouse / MSSQL with auto dialect detection and typed sqlx decoding), SSH terminal, S3 object listing / download, SFTP browsing / upload / download and Redis key / value browsing.
- Resource registration supports per-kind connection config and optional execution node binding; resources expose `fd_config` / `fd_node` and never return stored credentials.
- Workbench HTTP / WebSocket APIs with node selection rules and credential-free audit records.
- Workspace resource tabs with real SQL / SSH / S3 / SFTP / Redis panels, terminal resize / copy / paste / clear / fullscreen / reconnect and a conversation input-outline sidebar.
- Windows one-click node install script (`scripts/install.ps1`) served at `/install.ps1` and attached to GitHub Releases.

### Changed
- SQL workbench dialect defaults to `auto` (protocol probing) and can be overridden per resource; `MySQL` is merged into the `SQL` resource kind.
- Linux CI jobs run directly on Ubuntu 24.04 runners instead of nested Debian containers.

### Fixed
- Node heartbeat failures report the full underlying error chain, add jittered backoff and log recovery.
- Agent discovery scans common toolchain directories and recognizes `npx` / `uvx` distributed entries without installing during discovery.
- Conversations expose a sidebar that jumps to the user's earlier messages.

## [0.1.13] - 2026-12-28

### Added
- Windows and macOS desktop `fdnode` builds in the release workflow, with all-platform node binaries baked into the Hub Docker image and served by `GET /api/node-binary` / `GET /api/node-binary.sha256`; `scripts/install.sh` registers systemd user / launchd services and `fdnode` self-upgrades against the Hub version.
- Resource registration account / credential fields and a `GET /api/environments/:name/resources/:id/workbench` access projection: the Hub decrypts stored credentials for the workbench path and only returns the username, masked hint and readiness, never plaintext.
- Official GitHub / GitLab OAuth authorization-code flow for Git platforms with public callback, encrypted token storage and manual token fallback.
- Node agent discovery deduplication by binary path and readable not-found guidance (ACP wrapper or manual bin).
- Audit record `detail` column and UI column; conversation event stream jump-to-bottom button.

### Changed
- Create / edit forms for environments, projects, providers, skills, Git platforms, resources, node bins and settings preferences are now dialogs instead of inline panels.
- Model provider configuration is passed to agents through ACP `session/new` / `session/resume` `_meta` instead of `FD_PROVIDER_*` process environment variables.
- Local node work directory defaults to `${FDNODE_DATA_DIR}/work`; join tokens are one-time only and tokenless restarts reuse the local key.
- Agent registry probe noise (`not found`) no longer floods the audit log.
- Dark theme sets `color-scheme`, custom scrollbar colors and readable `select option` styling across native controls.

### Fixed
- Session text, thinking and tool events are reported to the Hub as they are produced instead of being buffered for the whole turn; `agent_thought_chunk` is projected instead of dropped.
- Conversation stream no longer jumps back to the bottom while the user is reading history.
- Command palette and shortcuts overlay close on outside click; shortcuts dialog has a top-bar entry and `?` shortcut; `g e` navigates to environments.
- Restored the AI admission prompt copy action alongside the admission command.
- Resource rail lists environments with no resources and shows an explicit empty state; collapsible resource groups have clear affordances; duplicate settings entry removed.
- Initial setup guide can be reopened after navigating to the first environment.
- `session/resume` audit details record message length instead of message content.
- Rust and frontend line coverage kept at 100%.

## [0.1.12] - 2026-12-28

### Added
- Git platform issue sync: GitHub/GitLab open issue listing and unified projection, `GET /api/projects/:id/issues` snapshot endpoint, and session creation from issues via `issue_number` with `fd_issue_*` metadata.
- Project page issues panel with refresh, empty/error states and "start" action; issue chips in conversations and issue numbers on project board cards.

### Fixed
- Hide desktop keyboard shortcut hints on narrow/mobile screens.
- Fall back to selection copy when the async clipboard API is unavailable on plain HTTP.
- Ignore stale project issue responses after switching projects.

## [0.1.11] - 2026-12-27

### Added
- Single tag-triggered `.github/workflows/release.yml` with in-pipeline gates (`gate-static`, `gate-web`, `gate-coverage`), single frontend build, Linux musl static binaries for amd64/arm64, multi-arch GHCR Hub image, and GitHub Release with `install.sh` and `SHA256SUMS`.
- `fdhub` / `fdnode` `--version` support; Hub binary renamed to `fdhub`; `packages/web/bun.lock` committed.
- `install.sh` for verified Linux `fdnode` installation and README release/deployment docs.
- `scripts/check.sh` C7-C11 release pipeline policy gates with 28 negative self-tests.

### Changed
- `mise run ci` dependency list mirrors the release workflow gates and drops the duplicate `web-test` entry.
- Dockerfile supports `TARGETARCH` and OCI version labels for multi-arch builds.

## [0.1.10] - 2026-12-27

### Added
- Session model switching via ACP `session/set_model` / `session/set_config_option` with process-preserving hot switch and restart-plus-resume fallback.
- Same-node agent switching with a fixed work directory, unified summary handoff and reset of previous step projection.
- Hub switch APIs, `fd_switch_state` concurrency guard, and frontend switch buttons, dialogs and status chip.
- v2 prototype scenes, screenshots and docs for switching models and agents.

### Fixed
- Blocked resume, completion and UI send / complete actions while a session switch is in progress.
- Reused `PROBE_READY` instead of a hardcoded agent status string.

## [0.1.9] - 2026-12-26

### Added
- Project model with session ownership (`project_id`), multi-environment candidates, optional Git repository, merge strategy and defaults, plus archive/restore.
- Global Git platform objects (GitHub / GitLab) with encrypted tokens, masked hints and PR/MR create, state poll and merge APIs.
- Unified five-state session status (running, awaiting decision, awaiting acceptance, completed, failed) and an inbox for decision, acceptance and failed sessions.
- ACP `plan` step reporting projected into `session_steps` and session `fd_step_*` metadata.
- Node fixed work directories, Git bare cache and per-session worktrees pinned to `base_commit`, HTTPS token header injection and post-merge cleanup.
- Three merge strategies (`pr_manual`, `pr_auto`, `local_merge`), branch sync, handoff sessions and node-sticky resume.
- Frontend projects page, Git platforms page, new chat project picker, inbox filters, conversation header chips and step panel.

### Changed
- Schema rebuilt in place: retired tags removed and `projects`, `git_platforms`, `session_steps` added without compatibility layers.
- Frontend shell and prototype updated to section 32 (top bar Git platforms, left rail projects and sessions, mobile drawer).

### Fixed
- Closed 17 review findings across three rounds, including symlink containment, stuck merge state, coverage gaps and request field naming.
- Rust and frontend line coverage kept at 100%.

## [0.1.8] - 2026-12-22

### Added
- Centralized frontend API client for existing Hub endpoints, including manual registry bin, session create/resume, task decisions, resource grants/access, and read-all notifications.
- User-visible frontend flows and tests for registry bin entry, session creation/resume, and resource grant/access feedback.

### Changed
- PC and mobile frontend views brought closer to the final design prototype across shell, rail, workspace, sessions, environments, projects, tasks, notifications, audit, settings, and auth scenes.
- Frontend API calls now live in `packages/web/src/api.ts` instead of inline request construction in `App.vue`.
- Frontend state split into composables (`use-keyboard`, `use-panes`, `use-forms`) and shared helpers; sessions are identified by id instead of title.
- Hub internals split into `api`, `commands`, `history` and `status` modules with shared resource, status and command helpers.
- Node entry point split into `main.rs` and `tests.rs`; shared wire types and probe verdicts moved to `protocol`.
- The frontend is embedded only when the new `embed-web` Cargo feature is enabled (off by default; release builds enable it).

### Fixed
- Restored frontend API linkage for manual registry bin entry, session creation/resume, and resource grant/access.
- Fixed round-one acceptance findings for v0.1.8 and kept Rust and frontend line coverage at 100%.
- Hub: unique node names, atomic admission tokens, late command reports ignored, per-environment sync supersede, queued payload rewrite on rename, complete environment copies, secret config copy refusal, transactional resource id allocation, 0600 database file and transactional legacy adoption.
- Node: hard ACP request deadline, correct child-exit detection, shared request timeout, probe verdicts and session reply handling, tighter node key permissions.
- Web: credentials cleared after auth transitions, double submits guarded, copy-title writes to the clipboard, per-pane context expansion, saved-query loading.
- Policy gates: the C2 scanner understands raw strings and skips separate test modules; the coverage target directory is marker-guarded.

## [0.1.7] - 2026-12-22

### Added
- Backend mdflow read-only task projection (`fd_step`, `fd_review`, `fd_bugs`, `fd_report`, `fd_git_ref`, `fd_events`) with decision events deriving notification context from the projected task.
- Task decision API (`/api/projects/:name/tasks/:id/decision`) writing persistent notifications and audit records for approval, rejection, completion, and failure.
- Sensitive resource task grants with append-and-dedupe semantics and comma-injection validation.
- Mobile topbar quick navigation (environments, projects, sessions, search) with a visible drawer button.
- `docs/TASK-SPEC.md` defining the Foundry-to-mdflow adaptation rules.

### Fixed
- Mobile drawer button computed `display:none` in the 900px media query; now `display:inline-flex` and verified at 390x844.
- Multiple task grants on a sensitive resource no longer revoke previously granted tasks.
- Decision notification context no longer uses hardcoded step, review, bugs, report, or git reference values.
- PC and mobile layouts brought closer to the design prototype, including sidebar, toast, context menus, environment view, and persistent login sessions.

## [0.1.6] - 2026-12-22

### Added
- Notice mdflow context: step, review round, Bugs, report path, and git reference, with task drawer navigation from notices.
- Command palette search over project tasks by title or id, opening the matching task drawer.
- Planned v0.1.7 backend capability milestone and explicit v0.1.6 scope boundary.

### Fixed
- Mobile notice cards wrap long mdflow context without horizontal overflow at 390x844.
- Notice actions open a task drawer even when the referenced task is not present in the current task list.


## [0.1.3] - 2026-12-22

### Added
- Project CRUD with SQLite-backed create, rename, archive, and overview projection.
- Project statistics and static task board with four status columns and task drawer timeline skeleton.
- Automatic schema upgrade to version 2 for project tables while preserving existing settings and sessions.

### Changed
- Project page and task drawer now follow the final prototype project scene and keep the mobile layout usable at 390x844.


## [0.1.2] - 2026-12-21

### Added
- Environment CRUD with SQLite-backed snapshot copy, resource/MCP candidate management, agent configuration lists, config versioning, and sync visibility.
- Environment page wiring for node admission tokens, registry entry, node/agent projection, and real environment/resource API writes.
- Automatic schema upgrade on Hub startup, preserving existing settings and sessions while creating environment tables.

### Changed
- Production UI now follows the final prototype tokens and environment-page layout while keeping the mobile drawer behavior.

### Fixed
- Production pages now align with the final prototype styling and environment information hierarchy.
- Environment page now shows the prototype four-stat summary and the "View Agent" shortcut, with the mobile layout verified at 390x844.

## [0.1.1] - 2026-12-21

### Added
- Remote node identity, one-time admission tokens, active outbound join, continuous heartbeat, and Hub node status projection.
- Generic ACP client with registry metadata and manual binary discovery, 2s initialize tri-state probing, and session/list plus session/resume import.
- Workspace session creation, automatic selection, multi-pane layouts, session continuation, single-column event stream, and extended input area.
- Notification and audit records for node join, agent handshake failure, session creation, and session resume.

### Changed
- Web runtime APIs now require the single-user Web login session.
- Setup guide opens real environment, project, node token, and workspace flows.
- Removed the prototype-only top bar and made the mobile navigation drawer fit phone screens.
- Split Hub runtime state, routes, and tests into separate modules.

### Fixed
- `fdnode` heartbeat now repeats continuously and can be cancelled.
- Hub registry and manual binary settings are consumed by node discovery and rescan.
- ACP `session/resume` responses are checked instead of discarded.

## [0.1.0] - 2026-12-21

### Added
- Web shell with login, first-run password setup, setup guide, token renewal, logout confirmation, command palette, shortcuts, notifications, audit, settings, and Agent registry skeletons.
- Rust Hub with SQLite initialization, single-user password session APIs, health endpoint, and embedded static web assets.
- Docker image definition that packages prebuilt Hub artifacts and exposes port 8080.
- Repository quality gates for Rust, frontend, coverage, policy checks, and CI.

### Changed
- Frontend Vite server is local-only development tooling on `0.0.0.0:3002` and proxies to Hub on port 8080; production web assets are embedded in the Hub binary. `VITE_PORT`, `FDHUB_PROXY_TARGET`, and `FDHUB_BIND` can override the defaults.
- Frontend UI followed the prototype at `docs/design-prototype-final/index.html` (since replaced by `docs/design-prototype-v2/index.html`; the old prototype was deleted).

### Removed
- `packages/web/dev-hub.config.json` and its obsolete bind indirection.
