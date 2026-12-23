use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct RegistryEntry {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub repository: String,
    pub license: String,
    pub icon: String,
    pub distribution: String,
    #[serde(rename = "authMethods")]
    pub auth_methods: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct AgentProbe {
    pub id: String,
    pub name: String,
    pub status: String,
    pub fd_node: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fd_reason: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct SessionSummary {
    /// ACP names the field `sessionId` in `session/list` replies; older
    /// payloads use `id`. Both are accepted, and the Hub projection always
    /// serializes `id`.
    #[serde(alias = "sessionId")]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub cwd: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fd_node: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fd_agent: Option<String>,
    /// When this node last saw the session active, in Unix seconds. The Hub's
    /// session list shows it as the 更新 column.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fd_updated_at: Option<i64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_entry_uses_acp_field_shape() {
        let json = r#"{
            "id":"amp","name":"Amp","version":"0.13.0","description":"ACP agent",
            "repository":"https://example.invalid/amp","license":"Apache-2.0",
            "icon":"A","distribution":"binary","authMethods":[]
        }"#;
        let entry: RegistryEntry = serde_json::from_str(json).unwrap();
        assert_eq!(entry.id, "amp");
        assert!(entry.auth_methods.is_empty());
    }

    #[test]
    fn session_types_preserve_field_names() {
        let summary = SessionSummary {
            id: "s1".to_string(),
            title: "会话".to_string(),
            cwd: "/tmp".to_string(),
            fd_node: None,
            fd_agent: None,
            fd_updated_at: None,
        };
        let value = serde_json::to_value(summary).unwrap();
        assert!(value.get("session_id").is_none());
        assert_eq!(value["id"], "s1");
    }
}
