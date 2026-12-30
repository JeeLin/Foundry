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
    fd_credential_enc TEXT NOT NULL DEFAULT '',
    fd_credential_hint TEXT NOT NULL DEFAULT '',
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
    project_id TEXT NOT NULL DEFAULT '',
    node TEXT NOT NULL DEFAULT '',
    agent_session_id TEXT NOT NULL DEFAULT '',
    bypass INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL DEFAULT '在跑',
    work_dir TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    fd_flow TEXT NOT NULL DEFAULT '',
    fd_step_current TEXT NOT NULL DEFAULT '',
    fd_step_done INTEGER NOT NULL DEFAULT 0,
    fd_step_total INTEGER NOT NULL DEFAULT 0,
    base_commit TEXT NOT NULL DEFAULT '',
    fd_work_branch TEXT NOT NULL DEFAULT '',
    fd_node_id TEXT NOT NULL DEFAULT '',
    fd_pr_url TEXT NOT NULL DEFAULT '',
    fd_transfer_to TEXT NOT NULL DEFAULT '',
    fd_merge_state TEXT NOT NULL DEFAULT '',
    fd_switch_state TEXT NOT NULL DEFAULT '',
    fd_issue_number INTEGER NOT NULL DEFAULT 0,
    fd_issue_url TEXT NOT NULL DEFAULT '',
    fd_issue_title TEXT NOT NULL DEFAULT ''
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

CREATE TABLE projects (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    environments TEXT NOT NULL DEFAULT '[]',
    git_platform_id TEXT NOT NULL DEFAULT '',
    git_repo TEXT NOT NULL DEFAULT '',
    base_branch TEXT NOT NULL DEFAULT 'main',
    defaults TEXT NOT NULL DEFAULT '{}',
    merge_strategy TEXT NOT NULL DEFAULT 'pr_manual',
    archived INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE git_platforms (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL,
    base_url TEXT NOT NULL DEFAULT '',
    credential_enc TEXT NOT NULL DEFAULT '',
    credential_hint TEXT NOT NULL DEFAULT '',
    clone_protocol TEXT NOT NULL DEFAULT 'https',
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE project_issues (
    project_id TEXT NOT NULL,
    number INTEGER NOT NULL,
    title TEXT NOT NULL,
    body TEXT NOT NULL DEFAULT '',
    state TEXT NOT NULL DEFAULT 'open',
    labels TEXT NOT NULL DEFAULT '[]',
    url TEXT NOT NULL DEFAULT '',
    synced_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, number)
);

CREATE TABLE session_steps (
    session_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    title TEXT NOT NULL,
    status TEXT NOT NULL,
    started_at INTEGER,
    finished_at INTEGER,
    attempt INTEGER NOT NULL DEFAULT 1,
    fd_detail TEXT NOT NULL DEFAULT '{}',
    PRIMARY KEY (session_id, seq)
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
    tags TEXT NOT NULL DEFAULT '[]',
    os TEXT NOT NULL DEFAULT '',
    arch TEXT NOT NULL DEFAULT '',
    hostname TEXT NOT NULL DEFAULT '',
    version TEXT NOT NULL DEFAULT '',
    log_tail TEXT NOT NULL DEFAULT ''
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
    detail TEXT NOT NULL DEFAULT '',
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
