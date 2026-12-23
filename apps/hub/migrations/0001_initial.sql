CREATE TABLE settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE sessions (
    token TEXT PRIMARY KEY,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
);

CREATE TABLE environments (
    name TEXT PRIMARY KEY,
    config_version INTEGER NOT NULL DEFAULT 1,
    sync_status TEXT NOT NULL DEFAULT '待同步',
    synced_at INTEGER NOT NULL DEFAULT 0,
    next_resource_id INTEGER NOT NULL DEFAULT 1
);

CREATE TABLE resources (
    environment TEXT NOT NULL,
    id INTEGER NOT NULL,
    name TEXT NOT NULL,
    address TEXT NOT NULL,
    mcp INTEGER NOT NULL DEFAULT 0,
    mode TEXT NOT NULL DEFAULT '只读',
    fd_sensitive INTEGER NOT NULL DEFAULT 0,
    fd_task_grants TEXT NOT NULL DEFAULT '',
    fd_kind TEXT NOT NULL DEFAULT '',
    fd_username TEXT NOT NULL DEFAULT '',
    fd_credential_ref TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (environment, id)
);

CREATE TABLE config_items (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    environment TEXT NOT NULL,
    group_name TEXT NOT NULL,
    name TEXT NOT NULL,
    value TEXT NOT NULL,
    secret INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE projects (
    name TEXT PRIMARY KEY,
    environment TEXT NOT NULL DEFAULT '',
    archived INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE project_tasks (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    status TEXT NOT NULL,
    meta TEXT NOT NULL DEFAULT '',
    why TEXT NOT NULL DEFAULT '',
    fd_step TEXT NOT NULL DEFAULT '',
    fd_review TEXT NOT NULL DEFAULT '',
    fd_bugs TEXT NOT NULL DEFAULT '',
    fd_report TEXT NOT NULL DEFAULT '',
    fd_git_ref TEXT NOT NULL DEFAULT '',
    fd_events TEXT NOT NULL DEFAULT ''
);
