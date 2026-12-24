CREATE TABLE settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

-- Web login cookie tokens (authentication, not agent conversations).
CREATE TABLE sessions (
    token TEXT PRIMARY KEY,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
);

CREATE TABLE environments (
    name TEXT PRIMARY KEY,
    purpose TEXT NOT NULL DEFAULT '',
    admission TEXT NOT NULL DEFAULT '一次性令牌',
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
    fd_session_grants TEXT NOT NULL DEFAULT '',
    fd_kind TEXT NOT NULL DEFAULT '',
    fd_username TEXT NOT NULL DEFAULT '',
    fd_credential_ref TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (environment, id)
);

CREATE TABLE chat_sessions (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    message TEXT NOT NULL DEFAULT '',
    environment TEXT NOT NULL DEFAULT '',
    agent TEXT NOT NULL DEFAULT '',
    model_provider TEXT NOT NULL DEFAULT '',
    model TEXT NOT NULL DEFAULT '',
    tag TEXT NOT NULL DEFAULT '',
    node TEXT NOT NULL DEFAULT '',
    agent_session_id TEXT NOT NULL DEFAULT '',
    bypass INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL DEFAULT '在跑',
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE session_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    body TEXT NOT NULL,
    tool_name TEXT NOT NULL DEFAULT '',
    tool_detail TEXT NOT NULL DEFAULT '',
    diff TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL
);

CREATE INDEX session_events_session ON session_events (session_id, id);

CREATE TABLE tags (
    name TEXT PRIMARY KEY,
    environments TEXT NOT NULL DEFAULT '[]',
    node_selector TEXT NOT NULL DEFAULT '',
    defaults TEXT NOT NULL DEFAULT ''
);

CREATE TABLE providers (
    name TEXT PRIMARY KEY,
    endpoint TEXT NOT NULL,
    default_model TEXT NOT NULL DEFAULT '',
    models TEXT NOT NULL DEFAULT '[]',
    credential_enc TEXT NOT NULL DEFAULT '',
    credential_hint TEXT NOT NULL DEFAULT ''
);

CREATE TABLE skills (
    name TEXT PRIMARY KEY,
    body TEXT NOT NULL
);

CREATE TABLE preferences (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    tag TEXT NOT NULL DEFAULT '',
    text TEXT NOT NULL
);

CREATE TABLE approval_rules (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    environment TEXT NOT NULL,
    action TEXT NOT NULL,
    condition TEXT NOT NULL DEFAULT '',
    enabled INTEGER NOT NULL DEFAULT 1
);

CREATE TABLE runtime_meta (
    key TEXT PRIMARY KEY,
    value INTEGER NOT NULL
);

INSERT INTO runtime_meta (key, value) VALUES ('scan_epoch', 0);

CREATE TABLE admission_tokens (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    token TEXT NOT NULL UNIQUE,
    environment TEXT NOT NULL DEFAULT '',
    revoked INTEGER NOT NULL DEFAULT 0,
    used INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE nodes (
    fingerprint TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    last_seen INTEGER NOT NULL,
    environment TEXT NOT NULL DEFAULT '',
    agents TEXT NOT NULL DEFAULT '[]',
    sessions TEXT NOT NULL DEFAULT '[]',
    tags TEXT NOT NULL DEFAULT '[]'
);

CREATE TABLE registry_entries (
    position INTEGER PRIMARY KEY,
    body TEXT NOT NULL
);

CREATE TABLE manual_bins (
    bin TEXT PRIMARY KEY
);

CREATE TABLE notifications (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL,
    title TEXT NOT NULL,
    meta TEXT NOT NULL,
    read INTEGER NOT NULL DEFAULT 0,
    task_id TEXT NOT NULL DEFAULT '',
    context TEXT
);

CREATE TABLE audit (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    object TEXT NOT NULL,
    action TEXT NOT NULL,
    source TEXT NOT NULL,
    result TEXT NOT NULL,
    at INTEGER NOT NULL
);

CREATE TABLE node_commands (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    node_name TEXT NOT NULL,
    kind TEXT NOT NULL,
    payload TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT '待下发',
    result TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE UNIQUE INDEX nodes_name_unique ON nodes (name);
CREATE INDEX node_commands_pending ON node_commands (node_name, status, id);
CREATE INDEX idx_nodes_environment ON nodes (environment);
CREATE INDEX idx_admission_tokens_environment ON admission_tokens (environment);

CREATE TABLE permission_requests (
    request_id TEXT NOT NULL,
    node_name TEXT NOT NULL,
    session_id TEXT NOT NULL,
    title TEXT NOT NULL,
    tool_name TEXT NOT NULL DEFAULT '',
    options TEXT NOT NULL DEFAULT '[]',
    status TEXT NOT NULL DEFAULT 'pending',
    decision TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (node_name, request_id)
);
CREATE INDEX idx_permission_session ON permission_requests (session_id, status);
