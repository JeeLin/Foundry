use serde::{Deserialize, Deserializer, Serialize};

/// One agent in the ACP Registry or in our local cache.
///
/// The real ACP Registry (`registry.json`) describes `distribution` as an
/// object keyed by `binary` / `npx` / `uvx`, and usually omits `authMethods`.
/// We project it explicitly to the string field this struct exposes instead of
/// passing arbitrary JSON through; see `project_distribution`.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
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

#[derive(Deserialize)]
struct RawRegistryEntry {
    id: String,
    name: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    repository: String,
    #[serde(default)]
    license: String,
    #[serde(default)]
    icon: String,
    distribution: serde_json::Value,
    #[serde(default, rename = "authMethods")]
    auth_methods: Option<serde_json::Value>,
}

impl<'de> Deserialize<'de> for RegistryEntry {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = RawRegistryEntry::deserialize(deserializer)?;
        Ok(RegistryEntry {
            id: raw.id,
            name: raw.name,
            version: raw.version,
            description: raw.description,
            repository: raw.repository,
            license: raw.license,
            icon: raw.icon,
            distribution: project_distribution(&raw.distribution)
                .map_err(serde::de::Error::custom)?,
            auth_methods: project_auth_methods(raw.auth_methods.as_ref()),
        })
    }
}

/// Explicit projection of an ACP `distribution` value to our string field.
///
/// A plain string is kept as-is. The registry's object form becomes the kind
/// and package it describes, preferring `binary`, then `npx`, then `uvx`:
/// `binary`, `npx @scope/package`, `uvx package`. Nothing here installs or
/// upgrades anything; the string is metadata for display and discovery.
pub fn project_distribution(value: &serde_json::Value) -> Result<String, String> {
    match value {
        serde_json::Value::String(text) => Ok(text.clone()),
        serde_json::Value::Object(map) => {
            for kind in ["binary", "npx", "uvx"] {
                if let Some(inner) = map.get(kind) {
                    let package = inner.get("package").and_then(serde_json::Value::as_str);
                    return Ok(match (kind, package) {
                        ("binary", _) => "binary".to_string(),
                        (_, Some(package)) => format!("{kind} {package}"),
                        (_, None) => kind.to_string(),
                    });
                }
            }
            Err("distribution 对象里没有 binary / npx / uvx".to_string())
        }
        _ => Err("distribution 必须是字符串或 binary / npx / uvx 对象".to_string()),
    }
}

fn project_auth_methods(value: Option<&serde_json::Value>) -> Vec<String> {
    let Some(serde_json::Value::Array(items)) = value else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| match item {
            serde_json::Value::String(text) => Some(text.clone()),
            serde_json::Value::Object(map) => map
                .get("id")
                .or_else(|| map.get("name"))
                .and_then(serde_json::Value::as_str)
                .map(str::to_string),
            _ => None,
        })
        .collect()
}

#[derive(Deserialize)]
struct RegistryDocument {
    agents: Vec<RegistryEntry>,
}

/// Parses the ACP Registry `registry.json` envelope (`{ "version", "agents" }`)
/// into our entries; an invalid document is a readable error, never a panic.
pub fn parse_registry_document(body: &str) -> Result<Vec<RegistryEntry>, String> {
    let document: RegistryDocument =
        serde_json::from_str(body).map_err(|error| format!("Registry 数据格式不对：{error}"))?;
    Ok(document.agents)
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
    fn registry_document_projects_distribution_objects_and_auth_methods() {
        let body = r#"{
            "version":"1.0.0",
            "agents":[
                {"id":"amp-acp","name":"Amp","version":"0.13.0","distribution":{"binary":{"linux-x86_64":{"archive":"u","cmd":"./amp"}}}},
                {"id":"auggie","name":"Auggie","version":"1.3.1","repository":"","license":"MIT","icon":"I","distribution":{"npx":{"package":"@augmentcode/auggie@1.3.1","args":["--acp"]}},"authMethods":["browser",{"id":"token","name":"Token"},7]},
                {"id":"fast","name":"Fast","distribution":{"uvx":{"package":"fast-agent-acp==0.10.66"}}}
            ]
        }"#;
        let entries = parse_registry_document(body).unwrap();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].distribution, "binary");
        assert_eq!(entries[0].version, "0.13.0");
        assert_eq!(entries[1].distribution, "npx @augmentcode/auggie@1.3.1");
        assert_eq!(entries[1].auth_methods, vec!["browser", "token"]);
        assert_eq!(entries[2].distribution, "uvx fast-agent-acp==0.10.66");
        assert!(entries[2].auth_methods.is_empty());
        let named = serde_json::json!({"id":"t","name":"T","distribution":"","authMethods":[{"name":"OAuth"}]});
        let entry: RegistryEntry = serde_json::from_value(named).unwrap();
        assert_eq!(entry.auth_methods, vec!["OAuth"]);
        assert_eq!(
            project_distribution(&serde_json::json!({"npx":{}})).unwrap(),
            "npx"
        );
        assert!(project_distribution(&serde_json::json!({"other":{}})).is_err());
        assert!(project_distribution(&serde_json::json!(7)).is_err());
        assert!(parse_registry_document("{}").is_err());
        assert!(parse_registry_document("not json").is_err());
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
