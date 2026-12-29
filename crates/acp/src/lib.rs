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
    /// Executable name projected from the current platform's registry
    /// `binary` entry. Empty when the registry only offers an installer
    /// command (npx/uvx) that we deliberately never run.
    #[serde(default)]
    pub fd_bin: String,
    /// Arguments the registry associates with `fd_bin` (for example
    /// `opencode` needs `acp`).
    #[serde(default)]
    pub fd_args: Vec<String>,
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
    #[serde(default)]
    fd_bin: String,
    #[serde(default)]
    fd_args: Vec<String>,
}

impl<'de> Deserialize<'de> for RegistryEntry {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = RawRegistryEntry::deserialize(deserializer)?;
        let (distribution, binary, args) =
            project_distribution(&raw.distribution).map_err(serde::de::Error::custom)?;
        Ok(RegistryEntry {
            id: raw.id,
            name: raw.name,
            version: raw.version,
            description: raw.description,
            repository: raw.repository,
            license: raw.license,
            icon: raw.icon,
            distribution,
            auth_methods: project_auth_methods(raw.auth_methods.as_ref()),
            fd_bin: if raw.fd_bin.is_empty() {
                binary
            } else {
                raw.fd_bin
            },
            fd_args: if raw.fd_args.is_empty() {
                args
            } else {
                raw.fd_args
            },
        })
    }
}

/// Explicit projection of an ACP `distribution` value to our string field.
///
/// A plain string is kept as-is. The registry's object form becomes the kind
/// and package it describes, preferring `binary`, then `npx`, then `uvx`:
/// `binary`, `npx @scope/package`, `uvx package`. Launcher entries keep their
/// registry-provided arguments in `fd_args` (`npx -y <package> <args...>` /
/// `uvx <package> <args...>`). Nothing here installs or upgrades anything; the
/// string is metadata for display, discovery and an explicit launch.
pub fn project_distribution(
    value: &serde_json::Value,
) -> Result<(String, String, Vec<String>), String> {
    match value {
        serde_json::Value::String(text) => Ok((text.clone(), String::new(), Vec::new())),
        serde_json::Value::Object(map) => {
            for kind in ["binary", "npx", "uvx"] {
                if let Some(inner) = map.get(kind) {
                    let package = inner.get("package").and_then(serde_json::Value::as_str);
                    let distribution = match (kind, package) {
                        ("binary", _) => "binary".to_string(),
                        (_, Some(package)) => format!("{kind} {package}"),
                        (_, None) => kind.to_string(),
                    };
                    let (binary, args) = if kind == "binary" {
                        project_binary_launch(inner)
                    } else {
                        (String::new(), project_launcher_args(inner))
                    };
                    return Ok((distribution, binary, args));
                }
            }
            Err("distribution 对象里没有 binary / npx / uvx".to_string())
        }
        _ => Err("distribution 必须是字符串或 binary / npx / uvx 对象".to_string()),
    }
}

/// Arguments a launcher distribution (`npx` / `uvx`) passes to the package.
/// The package itself lives in the projected `distribution` string, so only
/// the trailing arguments belong in `fd_args`.
fn project_launcher_args(inner: &serde_json::Value) -> Vec<String> {
    inner
        .get("args")
        .and_then(serde_json::Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn project_binary_launch(inner: &serde_json::Value) -> (String, Vec<String>) {
    let Some(platforms) = inner.as_object() else {
        return (String::new(), Vec::new());
    };
    let preferred = current_platform_keys();
    let selected = preferred
        .iter()
        .find_map(|key| platforms.get(key))
        .or_else(|| platforms.values().next());
    let Some(selected) = selected else {
        return (String::new(), Vec::new());
    };
    let binary = selected
        .get("cmd")
        .and_then(serde_json::Value::as_str)
        .and_then(|cmd| std::path::Path::new(cmd).file_name())
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_string();
    let args = selected
        .get("args")
        .and_then(serde_json::Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    (binary, args)
}

fn current_platform_keys() -> Vec<String> {
    platform_keys(std::env::consts::OS, std::env::consts::ARCH)
}

fn platform_keys(raw_os: &str, arch: &str) -> Vec<String> {
    let os = match raw_os {
        "macos" => "darwin",
        "windows" => "windows",
        other => other,
    };
    vec![
        format!("{os}-{arch}"),
        format!("{os}-{arch}-musl"),
        format!("{os}-{}", if arch == "aarch64" { "arm64" } else { "x64" }),
    ]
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

/// One entry of an ACP `plan` update. Field names and the `status` enum are
/// copied verbatim from ACP; Foundry does not rename them.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct PlanEntry {
    pub content: String,
    #[serde(default)]
    pub priority: String,
    pub status: String,
}

/// Parses a `session/update` payload into plan entries. Returns `None` when
/// the update is not a `plan` notification or carries no `entries` array.
/// Empty contents and unknown statuses are dropped so a malformed entry never
/// breaks the turn or invents a step.
pub fn parse_plan_entries(update: &serde_json::Value) -> Option<Vec<PlanEntry>> {
    if update
        .get("sessionUpdate")
        .and_then(serde_json::Value::as_str)
        != Some("plan")
    {
        return None;
    }
    let entries = update
        .get("entries")
        .and_then(serde_json::Value::as_array)?;
    let mut out = Vec::new();
    for entry in entries {
        let content = entry
            .get("content")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .trim();
        if content.is_empty() {
            continue;
        }
        let status = entry
            .get("status")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        if !matches!(status, "pending" | "in_progress" | "completed") {
            tracing::debug!(status, content, "ignoring plan entry with unknown status");
            continue;
        }
        let priority = entry
            .get("priority")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string();
        out.push(PlanEntry {
            content: content.to_string(),
            priority,
            status: status.to_string(),
        });
    }
    Some(out)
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
            let text = text_of(update);
            if text.is_empty() {
                None
            } else {
                Some(line("agent", text, String::new(), String::new()))
            }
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
        assert!(entry.fd_bin.is_empty());
        assert!(entry.fd_args.is_empty());
    }

    #[test]
    fn registry_entry_keeps_explicit_fd_overrides() {
        let json = r#"{
            "id":"custom","name":"Custom","version":"0.1.0","distribution":"binary",
            "fd_bin":"/opt/custom/acp","fd_args":["--stdio"],"authMethods":[]
        }"#;
        let entry: RegistryEntry = serde_json::from_str(json).unwrap();
        assert_eq!(entry.fd_bin, "/opt/custom/acp");
        assert_eq!(entry.fd_args, vec!["--stdio"]);
    }

    #[test]
    fn registry_document_projects_distribution_objects_and_auth_methods() {
        let body = r#"{
            "version":"1.0.0",
            "agents":[
                {"id":"amp-acp","name":"Amp","version":"0.13.0","distribution":{"binary":{"linux-x86_64":{"archive":"u","cmd":"./amp","args":["acp"]}}}},
                {"id":"auggie","name":"Auggie","version":"1.3.1","repository":"","license":"MIT","icon":"I","distribution":{"npx":{"package":"@augmentcode/auggie@1.3.1","args":["--acp"]}},"authMethods":["browser",{"id":"token","name":"Token"},7]},
                {"id":"fast","name":"Fast","distribution":{"uvx":{"package":"fast-agent-acp==0.10.66"}}}
            ]
        }"#;
        let entries = parse_registry_document(body).unwrap();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].distribution, "binary");
        assert_eq!(entries[0].version, "0.13.0");
        assert_eq!(entries[0].fd_bin, "amp");
        assert_eq!(entries[0].fd_args, vec!["acp"]);
        assert_eq!(entries[1].distribution, "npx @augmentcode/auggie@1.3.1");
        assert!(entries[1].fd_bin.is_empty());
        assert_eq!(entries[1].fd_args, vec!["--acp"]);
        assert_eq!(entries[1].auth_methods, vec!["browser", "token"]);
        assert_eq!(entries[2].distribution, "uvx fast-agent-acp==0.10.66");
        assert!(entries[2].fd_args.is_empty());
        assert!(entries[2].auth_methods.is_empty());
        let named = serde_json::json!({"id":"t","name":"T","distribution":"","authMethods":[{"name":"OAuth"}]});
        let entry: RegistryEntry = serde_json::from_value(named).unwrap();
        assert_eq!(entry.auth_methods, vec!["OAuth"]);
        assert_eq!(
            project_distribution(&serde_json::json!({"npx":{}}))
                .unwrap()
                .0,
            "npx"
        );
        let non_object_binary = serde_json::json!({"binary": "not-an-object"});
        assert_eq!(
            project_binary_launch(&non_object_binary),
            (String::new(), Vec::new())
        );
        assert_eq!(
            project_binary_launch(&serde_json::json!("not-an-object")),
            (String::new(), Vec::new())
        );
        assert_eq!(
            platform_keys("macos", "aarch64"),
            vec!["darwin-aarch64", "darwin-aarch64-musl", "darwin-arm64"]
        );
        assert_eq!(
            platform_keys("windows", "x86_64"),
            vec!["windows-x86_64", "windows-x86_64-musl", "windows-x64"]
        );
        assert_eq!(
            platform_keys("linux", "x86_64"),
            vec!["linux-x86_64", "linux-x86_64-musl", "linux-x64"]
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
        let event = project_update(&thought).unwrap();
        assert_eq!(event.kind, "agent");
        assert_eq!(event.body, "想");
        let empty = serde_json::json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":""}});
        assert!(project_update(&empty).is_none());
        let unnamed = serde_json::json!({"sessionUpdate":"tool_call_update","kind":"read"});
        let event = project_update(&unnamed).unwrap();
        assert_eq!(event.tool_name, "read");
        assert!(project_update(&serde_json::json!({"sessionUpdate":"unknown"})).is_none());
    }

    #[test]
    fn parse_plan_entries_reads_acp_plan_updates() {
        let update = serde_json::json!({
            "sessionUpdate": "plan",
            "entries": [
                {"content": "分析", "priority": "high", "status": "completed", "_meta": {"x": 1}},
                {"content": "实现", "status": "in_progress"},
                {"content": " ", "status": "pending"},
                {"content": "坏状态", "status": "blocked"}
            ]
        });
        let entries = parse_plan_entries(&update).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].content, "分析");
        assert_eq!(entries[0].priority, "high");
        assert_eq!(entries[0].status, "completed");
        assert_eq!(entries[1].priority, "");
        assert_eq!(entries[1].status, "in_progress");
    }

    #[test]
    fn parse_plan_entries_ignores_non_plan_and_missing_entries() {
        assert!(
            parse_plan_entries(&serde_json::json!({"sessionUpdate": "agent_message_chunk"}))
                .is_none()
        );
        assert!(parse_plan_entries(&serde_json::json!({"sessionUpdate": "plan"})).is_none());
        assert!(
            parse_plan_entries(&serde_json::json!({"sessionUpdate": "plan", "entries": "x"}))
                .is_none()
        );
    }

    #[test]
    fn project_update_does_not_turn_plan_into_a_plain_tool_event() {
        let update = serde_json::json!({"sessionUpdate": "plan", "entries": []});
        assert!(project_update(&update).is_none());
    }
}
