-- The Hub no longer invents session ids: the agent assigns them and the node
-- reports them back, so the counter is gone.
DELETE FROM runtime_meta WHERE key = 'session_seq';
