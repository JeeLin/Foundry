-- Resource workbench schema. Resources now have a globally unique id so a
-- global resource (environment = '') can be opened from any environment.
-- A resource is either global (environment = ''), environment-scoped
-- (environment set, fd_node empty) or node-scoped (fd_node set, which must
-- belong to the resource environment).
CREATE TABLE resources_new (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    environment TEXT NOT NULL DEFAULT '',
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
    fd_config TEXT NOT NULL DEFAULT '{}',
    fd_node TEXT NOT NULL DEFAULT ''
);

INSERT INTO resources_new (
    environment, name, address, mcp, mode, fd_sensitive, fd_session_grants,
    fd_kind, fd_username, fd_credential_enc, fd_credential_hint
)
SELECT
    environment, name, address, mcp, mode, fd_sensitive, fd_session_grants,
    fd_kind, fd_username, fd_credential_enc, fd_credential_hint
FROM resources
ORDER BY environment, id;

DROP TABLE resources;
ALTER TABLE resources_new RENAME TO resources;

-- Per-environment resource switches. A missing row means enabled, so a newly
-- registered global resource is available everywhere by default. Saving the
-- environment checklist writes one row per candidate with its enabled flag.
CREATE TABLE environment_resources (
    environment TEXT NOT NULL,
    resource_id INTEGER NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1,
    PRIMARY KEY (environment, resource_id)
);
