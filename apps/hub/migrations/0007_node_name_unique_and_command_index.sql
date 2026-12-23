-- Command routing is by node name, so a name must identify exactly one node:
-- two fingerprints sharing a name could otherwise steal each other's commands.
CREATE UNIQUE INDEX nodes_name_unique ON nodes (name);
CREATE INDEX node_commands_pending ON node_commands (node_name, status, id);
