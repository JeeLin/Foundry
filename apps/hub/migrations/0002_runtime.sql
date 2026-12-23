CREATE TABLE runtime_meta (
    key TEXT PRIMARY KEY,
    value INTEGER NOT NULL
);

INSERT INTO runtime_meta (key, value) VALUES ('scan_epoch', 0), ('session_seq', 0);

CREATE TABLE admission_tokens (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    token TEXT NOT NULL UNIQUE,
    revoked INTEGER NOT NULL DEFAULT 0,
    used INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE nodes (
    fingerprint TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    last_seen INTEGER NOT NULL,
    agents TEXT NOT NULL DEFAULT '[]',
    sessions TEXT NOT NULL DEFAULT '[]'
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
