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

/// One event in a conversation stream after projecting an ACP update.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct AcpEvent {
    pub kind: String,
    pub body: String,
    pub tool_name: String,
    pub tool_detail: String,
}

fn text_of(update: &serde_json::Value) -> String {
    update
        .get("content")
        .and_then(|content| content.get("text"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// Projects one `session/update` update into the Hub's event stream kind. An
/// update the client does not understand yields `None` instead of inventing an
/// event, so newer agent payloads never break the stream.
pub fn project_update(update: &serde_json::Value) -> Option<AcpEvent> {
    let line = |kind: &str, body: String, tool_name: String, tool_detail: String| AcpEvent {
        kind: kind.to_string(),
        body,
        tool_name,
        tool_detail,
    };
    let text_field = |key: &str| {
        update
            .get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    match update
        .get("sessionUpdate")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
    {
        "agent_message_chunk" | "agent_thought_chunk" => {
            Some(line("agent", text_of(update), String::new(), String::new()))
        }
        "tool_call" | "tool_call_update" => {
            let title = text_field("title");
            let name = if title.is_empty() {
                text_field("kind")
            } else {
                title.clone()
            };
            let detail = text_field("status");
            Some(line("tool", title, name, detail))
        }
        _ => None,
    }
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

    #[test]
    fn updates_project_into_conversation_events() {
        let chunk = serde_json::json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"你好"}});
        let event = project_update(&chunk).unwrap();
        assert_eq!(event.kind, "agent");
        assert_eq!(event.body, "你好");
        let tool = serde_json::json!({"sessionUpdate":"tool_call","title":"读取文件","kind":"read","status":"in_progress"});
        let event = project_update(&tool).unwrap();
        assert_eq!(event.kind, "tool");
        assert_eq!(event.tool_name, "读取文件");
        assert_eq!(event.tool_detail, "in_progress");
        let thought =
            serde_json::json!({"sessionUpdate":"agent_thought_chunk","content":{"text":"想"}});
        assert_eq!(project_update(&thought).unwrap().body, "想");
        let unnamed = serde_json::json!({"sessionUpdate":"tool_call_update","kind":"read"});
        let event = project_update(&unnamed).unwrap();
        assert_eq!(event.tool_name, "read");
        assert!(project_update(&serde_json::json!({"sessionUpdate":"unknown"})).is_none());
    }
}
