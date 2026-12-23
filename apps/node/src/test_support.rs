//! Helpers shared by the node's test modules.

/// Shell snippet fake agents use to echo the JSON-RPC request id back. Kept in
/// one place so every script extracts the id the same way; a change here can
/// no longer leave one script silently emitting an empty id.
pub(crate) const READ_ID: &str =
    r#"id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')"#;

/// Placeholder that expands to [`READ_ID`], so scripts stay plain raw strings
/// and do not need `format!` (which would mangle their JSON braces).
pub(crate) const READ_ID_PLACEHOLDER: &str = "__READ_ID__";

pub(crate) fn with_read_id(body: &str) -> String {
    body.replace(READ_ID_PLACEHOLDER, READ_ID)
}
