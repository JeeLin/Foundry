-- Conversation attachments staged by the Hub before they are bound to a
-- session. An empty session_id marks an upload that has not been sent yet.
CREATE TABLE session_attachments (
    id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL DEFAULT '',
    name TEXT NOT NULL,
    mime TEXT NOT NULL,
    size INTEGER NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE INDEX session_attachments_session ON session_attachments (session_id);
