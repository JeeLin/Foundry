-- Sessions can be archived before deletion. Archived sessions stay in the
-- database (and can be restored) but are hidden from the normal lists until
-- the user explicitly asks to see them.
ALTER TABLE chat_sessions ADD COLUMN archived INTEGER NOT NULL DEFAULT 0;

CREATE INDEX idx_chat_sessions_archived ON chat_sessions (archived);
