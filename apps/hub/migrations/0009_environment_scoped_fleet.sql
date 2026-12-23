-- Nodes and admission tokens belong to exactly one environment: an
-- environment is where a node is registered, and its token admits into it.
ALTER TABLE nodes ADD COLUMN environment TEXT NOT NULL DEFAULT '';
ALTER TABLE admission_tokens ADD COLUMN environment TEXT NOT NULL DEFAULT '';

-- Existing rows predate scoping. Attach them to the alphabetically-first
-- environment when one exists; with no environment they stay '' and a join
-- rejects the token instead of admitting into nothing.
UPDATE nodes SET environment = (SELECT name FROM environments ORDER BY name LIMIT 1)
WHERE environment = '' AND EXISTS (SELECT 1 FROM environments);
UPDATE admission_tokens SET environment = (SELECT name FROM environments ORDER BY name LIMIT 1)
WHERE environment = '' AND EXISTS (SELECT 1 FROM environments);

CREATE INDEX idx_nodes_environment ON nodes (environment);
CREATE INDEX idx_admission_tokens_environment ON admission_tokens (environment);
