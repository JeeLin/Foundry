//! ACP type projection for the agent-scan `initialize` probe.
//!
//! This is the ONLY crate allowed to `use agent_client_protocol_schema`.
//! Field names are copied verbatim from the schema crate's v1 types; no extra
//! fields are added. The projection keeps the rest of the workspace isolated
//! from protocol- crate upgrades.

use std::error::Error;
use std::fmt;

use agent_client_protocol_schema::v1::{
    AgentCapabilities as SchemaAgentCapabilities, InitializeRequest, InitializeResponse,
};
use agent_client_protocol_schema::ProtocolVersion;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// JSON-RPC request id used by the scan-only initialize probe.
pub const INITIALIZE_REQUEST_ID: i64 = 1;
/// Protocol version advertised by the scan-only initialize probe.
pub const PROTOCOL_VERSION: u16 = 1;

/// Projection of `agent_client_protocol_schema::v1::InitializeRequest`.
///
/// Field names follow the schema verbatim; the JSON wire shape is camelCase.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeParams {
    pub protocol_version: u16,
    pub client_capabilities: serde_json::Value,
    pub client_info: Option<serde_json::Value>,
    #[serde(rename = "_meta")]
    pub meta: Option<serde_json::Value>,
}

impl InitializeParams {
    /// Build the minimal initialize params: version 1, no client capabilities.
    pub fn new() -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION,
            client_capabilities: serde_json::json!({}),
            client_info: None,
            meta: None,
        }
    }
}

impl Default for InitializeParams {
    fn default() -> Self {
        Self::new()
    }
}

/// Projection of `agent_client_protocol_schema::v1::InitializeResponse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeResult {
    #[serde(default)]
    pub protocol_version: u16,
    #[serde(default)]
    pub agent_capabilities: AgentCapabilities,
    #[serde(default)]
    pub auth_methods: Vec<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_info: Option<serde_json::Value>,
    #[serde(rename = "_meta", default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<serde_json::Value>,
}

/// Projection of `agent_client_protocol_schema::v1::AgentCapabilities`.
///
/// Only fields needed for the page's capability-based buttons are projected.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentCapabilities {
    #[serde(default)]
    pub load_session: bool,
    #[serde(default)]
    pub prompt_capabilities: serde_json::Value,
    #[serde(default)]
    pub session_capabilities: serde_json::Value,
    #[serde(default)]
    pub mcp_capabilities: serde_json::Value,
    #[serde(default)]
    pub auth: serde_json::Value,
    #[serde(rename = "_meta", default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<serde_json::Value>,
}

// ---------------------------------------------------------------------------
// Stage-0 session method projections.
//
// Every field below is copied verbatim (name + wire shape) from the matching
// `agent_client_protocol_schema::v1` type. Complex nested schema types are
// kept as `serde_json::Value` so the wire shape is preserved exactly without
// re-deriving the schema's own enums here. Fields we add carry `fd_` prefix.
// ---------------------------------------------------------------------------

/// Projection of `agent_client_protocol_schema::v1::NewSessionRequest`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionNewParams {
    pub cwd: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub additional_directories: Vec<String>,
    // Some agents (opencode) reject `session/new` when `mcpServers` is
    // absent entirely, so the field is always emitted.
    #[serde(default)]
    pub mcp_servers: Vec<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<serde_json::Value>,
    #[serde(rename = "_meta", default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<serde_json::Value>,
}

/// Projection of `agent_client_protocol_schema::v1::NewSessionResponse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionNewResult {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modes: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_options: Option<Vec<serde_json::Value>>,
    #[serde(rename = "_meta", default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<serde_json::Value>,
}

/// Projection of `agent_client_protocol_schema::v1::PromptRequest`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionPromptParams {
    pub session_id: String,
    /// Content blocks; each value keeps the ACP `{ "type": ... }` shape verbatim.
    pub prompt: Vec<serde_json::Value>,
    #[serde(rename = "_meta", default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<serde_json::Value>,
}

/// Projection of `agent_client_protocol_schema::v1::StopReason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    EndTurn,
    MaxTokens,
    MaxTurnRequests,
    Refusal,
    Cancelled,
}

/// Projection of `agent_client_protocol_schema::v1::PromptResponse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionPromptResult {
    pub stop_reason: StopReason,
    #[serde(rename = "_meta", default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<serde_json::Value>,
}

/// Projection of `agent_client_protocol_schema::v1::CancelNotification`
/// (the `session/cancel` notification; it has no response).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionCancelParams {
    pub session_id: String,
    #[serde(rename = "_meta", default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<serde_json::Value>,
}

/// Projection of `agent_client_protocol_schema::v1::ToolCallStatus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolCallStatus {
    Pending,
    InProgress,
    Completed,
    Failed,
}

/// Projection of a tool call (`ToolCall` / `ToolCallUpdate`) with our `fd_`
/// duration extensions used by the event table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectedToolCall {
    /// The ACP `sessionUpdate` discriminator, kept for wire round-trip fidelity.
    #[serde(rename = "sessionUpdate")]
    pub session_update: String,
    pub tool_call_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<ToolCallStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_input: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_output: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fd_started_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fd_finished_at: Option<i64>,
}

/// Projected `SessionUpdate` union: text chunk, tool call, or preserved unknown.
#[derive(Debug, Clone, PartialEq)]
pub enum SessionEventKind {
    /// `user_message_chunk` / `agent_message_chunk` / `agent_thought_chunk`.
    Text(serde_json::Value),
    /// `tool_call` / `tool_call_update` projected into the five-element shape.
    ToolCall(Box<ProjectedToolCall>),
    /// Any other ACP update kind, preserved verbatim (never dropped).
    Unknown(serde_json::Value),
}

impl<'de> Deserialize<'de> for SessionEventKind {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        Ok(classify_session_update(value))
    }
}

impl Serialize for SessionEventKind {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        match self {
            Self::Text(value) | Self::Unknown(value) => value.serialize(serializer),
            Self::ToolCall(tool_call) => tool_call.serialize(serializer),
        }
    }
}

fn classify_session_update(value: serde_json::Value) -> SessionEventKind {
    match value.get("sessionUpdate").and_then(|v| v.as_str()) {
        Some("user_message_chunk" | "agent_message_chunk" | "agent_thought_chunk") => {
            SessionEventKind::Text(value)
        }
        Some("tool_call" | "tool_call_update") => {
            match serde_json::from_value::<ProjectedToolCall>(value.clone()) {
                Ok(tool_call) => SessionEventKind::ToolCall(Box::new(tool_call)),
                Err(_) => SessionEventKind::Unknown(value),
            }
        }
        _ => SessionEventKind::Unknown(value),
    }
}

/// Projection of `agent_client_protocol_schema::v1::SessionNotification`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionNotification {
    pub session_id: String,
    pub update: SessionEventKind,
    #[serde(rename = "_meta", default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<serde_json::Value>,
}

/// Projection of `agent_client_protocol_schema::v1::RequestPermissionRequest`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestPermissionParams {
    pub session_id: String,
    pub tool_call: serde_json::Value,
    pub options: Vec<serde_json::Value>,
    #[serde(rename = "_meta", default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<serde_json::Value>,
}

/// Projection of `agent_client_protocol_schema::v1::RequestPermissionResponse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestPermissionResult {
    pub outcome: serde_json::Value,
    #[serde(rename = "_meta", default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<serde_json::Value>,
}

/// Errors returned while decoding an initialize result.
#[derive(Debug)]
pub enum AcpError {
    /// The response line was not valid JSON.
    InvalidJson(serde_json::Error),
    /// The JSON-RPC envelope was missing or invalid.
    InvalidEnvelope(String),
    /// The JSON-RPC response was an error response.
    RpcError(String),
    /// The response carried an unexpected request id.
    UnexpectedId,
    /// The `result` did not match the ACP initialize schema.
    InvalidResult(String),
    /// The initialize request could not be serialized to JSON.
    SerializeRequest(serde_json::Error),
    /// A generic JSON-RPC result could not be deserialized into the target type.
    DecodeResult(String),
}

impl fmt::Display for AcpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidJson(error) => write!(f, "invalid initialize JSON: {error}"),
            Self::InvalidEnvelope(msg) => write!(f, "invalid initialize envelope: {msg}"),
            Self::RpcError(msg) => write!(f, "initialize RPC error: {msg}"),
            Self::UnexpectedId => f.write_str("initialize response id mismatch"),
            Self::InvalidResult(msg) => write!(f, "invalid initialize result: {msg}"),
            Self::SerializeRequest(error) => {
                write!(f, "cannot serialize initialize request: {error}")
            }
            Self::DecodeResult(msg) => write!(f, "cannot decode result: {msg}"),
        }
    }
}

impl Error for AcpError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::InvalidJson(error) | Self::SerializeRequest(error) => Some(error),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Stage-0 session listing / import projections and capability negotiation.
//
// Field names and the camelCase wire shape are copied verbatim from the
// matching `agent_client_protocol_schema::v1` types. `session/resume` reuses
// the `session/new` response shape. No `fd_` fields are needed here.
// ---------------------------------------------------------------------------

/// Projection of one entry returned by ACP `session/list`.
///
/// ACP exposes only `sessionId` and an optional `cwd` here. There is
/// deliberately no `title` field: inventing one would be self-deception
/// (stage-0 architecture decision), so unknown extra keys are simply dropped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfoProjection {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

/// Projection of `agent_client_protocol_schema::v1::ListSessionsResponse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionListResult {
    pub sessions: Vec<SessionInfoProjection>,
}

/// Projection of `agent_client_protocol_schema::v1::ResumeSessionRequest`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionResumeParams {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

/// Projection of `agent_client_protocol_schema::v1::ResumeSessionResponse`.
///
/// `session/resume` reuses the `session/new` response shape verbatim.
pub type SessionResumeResult = SessionNewResult;

/// ACP encodes capability presence as a non-null value: the real wire shape is
/// `{"sessionCapabilities":{"list":{},"resume":{}}}`, where `{}` means
/// supported and `null` means unsupported. A missing key is unsupported too.
/// Requiring a boolean `true` here would make every real agent read as false.
fn agent_supports_session(capabilities: &AgentCapabilities, capability: &str) -> bool {
    capabilities
        .session_capabilities
        .get(capability)
        .map(|value| !value.is_null())
        == Some(true)
}

/// Whether the agent advertises the ACP `session/list` capability.
pub fn agent_supports_session_list(capabilities: &AgentCapabilities) -> bool {
    agent_supports_session(capabilities, "list")
}

/// Whether the agent advertises the ACP `session/resume` capability.
pub fn agent_supports_session_resume(capabilities: &AgentCapabilities) -> bool {
    agent_supports_session(capabilities, "resume")
}

/// Decode one JSON-RPC response line into the initialize result projection.
///
/// The input is validated against the real ACP schema types first, then
/// projected into our local types. Malformed responses produce typed errors.
pub fn decode_initialize_result(text: &str) -> Result<InitializeResult, AcpError> {
    let value: serde_json::Value = serde_json::from_str(text).map_err(AcpError::InvalidJson)?;
    decode_initialize_value(value)
}

/// Validate and project an already-parsed JSON-RPC response value.
fn decode_initialize_value(value: serde_json::Value) -> Result<InitializeResult, AcpError> {
    decode_initialize_value_for_id(value, INITIALIZE_REQUEST_ID)
}

/// Validate and project a response to an `initialize` request with an
/// explicit expected id. Node issues the handshake through a generic
/// request/response channel, so it passes the id it actually sent.
pub fn decode_initialize_value_for_id(
    value: serde_json::Value,
    expected_id: i64,
) -> Result<InitializeResult, AcpError> {
    let object = value
        .as_object()
        .ok_or_else(|| AcpError::InvalidEnvelope("response is not an object".to_owned()))?;
    if object.get("jsonrpc").and_then(|v| v.as_str()) != Some("2.0") {
        return Err(AcpError::InvalidEnvelope(
            "missing or invalid jsonrpc version".to_owned(),
        ));
    }
    let id = object
        .get("id")
        .ok_or_else(|| AcpError::InvalidEnvelope("missing id".to_owned()))?;
    let expected_id = serde_json::json!(expected_id);
    if id != &expected_id {
        return Err(AcpError::UnexpectedId);
    }
    if let Some(error) = object.get("error") {
        if !error.is_null() {
            return Err(AcpError::RpcError(error.to_string()));
        }
    }
    let result = object
        .get("result")
        .ok_or_else(|| AcpError::InvalidEnvelope("missing result".to_owned()))?;
    let schema_result: InitializeResponse = serde_json::from_value(result.clone())
        .map_err(|error| AcpError::InvalidResult(error.to_string()))?;
    Ok(project_result(&schema_result))
}

/// Project a validated schema response into our local types.
fn project_result(schema: &InitializeResponse) -> InitializeResult {
    fn to_value<T: Serialize>(value: &T) -> serde_json::Value {
        serde_json::to_value(value).unwrap_or(serde_json::Value::Null)
    }
    InitializeResult {
        protocol_version: schema.protocol_version.as_u16(),
        agent_capabilities: project_capabilities(&schema.agent_capabilities),
        auth_methods: to_value(&schema.auth_methods)
            .as_array()
            .cloned()
            .unwrap_or_default(),
        agent_info: schema
            .agent_info
            .as_ref()
            .map(to_value)
            .filter(|v| !v.is_null()),
        meta: schema.meta.as_ref().map(to_value).filter(|v| !v.is_null()),
    }
}

/// Project the validated schema capabilities, keeping ACP field names verbatim.
fn project_capabilities(schema: &SchemaAgentCapabilities) -> AgentCapabilities {
    fn to_value<T: Serialize>(value: &T) -> serde_json::Value {
        serde_json::to_value(value).unwrap_or(serde_json::Value::Null)
    }
    AgentCapabilities {
        load_session: schema.load_session,
        prompt_capabilities: to_value(&schema.prompt_capabilities),
        session_capabilities: to_value(&schema.session_capabilities),
        mcp_capabilities: to_value(&schema.mcp_capabilities),
        auth: to_value(&schema.auth),
        meta: schema
            .meta
            .as_ref()
            .map(to_value)
            .filter(|value| !value.is_null()),
    }
}

/// Render the ACP initialize JSON-RPC request line sent on a child's stdin.
///
/// Serialization errors are returned to the caller instead of being masked by
/// a hard-coded fallback wire frame.
pub fn initialize_request_line() -> Result<String, AcpError> {
    let request = agent_client_protocol_schema::rpc::JsonRpcMessage::wrap(
        agent_client_protocol_schema::v1::Request {
            id: INITIALIZE_REQUEST_ID.into(),
            method: "initialize".into(),
            params: Some(InitializeRequest::new(ProtocolVersion::V1)),
        },
    );
    serialize_request_line(&request)
}

fn serialize_request_line<T: serde::Serialize>(request: &T) -> Result<String, AcpError> {
    serde_json::to_string(request).map_err(AcpError::SerializeRequest)
}

/// Encode one generic JSON-RPC request line with the given method, params and id.
///
/// Used by the session methods (session/new, session/prompt, ...) whose wire
/// shape is a JSON-RPC 2.0 request object.
pub fn encode_request_line(
    method: &str,
    params: &serde_json::Value,
    id: i64,
) -> Result<String, AcpError> {
    let request = serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params,
    });
    serde_json::to_string(&request).map_err(AcpError::SerializeRequest)
}

/// Decode one generic JSON-RPC response line into `T`.
///
/// Validates the envelope (`jsonrpc: "2.0"`, matching id, no non-null `error`)
/// before deserializing the `result` field into the caller's projection type.
pub fn decode_response_with_id<T: DeserializeOwned>(
    text: &str,
    expected_id: i64,
) -> Result<T, AcpError> {
    let value: serde_json::Value = serde_json::from_str(text).map_err(AcpError::InvalidJson)?;
    decode_response_value_with_id(value, expected_id)
}

fn decode_response_value_with_id<T: DeserializeOwned>(
    value: serde_json::Value,
    expected_id: i64,
) -> Result<T, AcpError> {
    let object = value
        .as_object()
        .ok_or_else(|| AcpError::InvalidEnvelope("response is not an object".to_owned()))?;
    if object.get("jsonrpc").and_then(|v| v.as_str()) != Some("2.0") {
        return Err(AcpError::InvalidEnvelope(
            "missing or invalid jsonrpc version".to_owned(),
        ));
    }
    let id = object
        .get("id")
        .ok_or_else(|| AcpError::InvalidEnvelope("missing id".to_owned()))?;
    if id != &serde_json::json!(expected_id) {
        return Err(AcpError::UnexpectedId);
    }
    if let Some(error) = object.get("error") {
        if !error.is_null() {
            return Err(AcpError::RpcError(error.to_string()));
        }
    }
    let result = object
        .get("result")
        .ok_or_else(|| AcpError::InvalidEnvelope("missing result".to_owned()))?;
    serde_json::from_value(result.clone())
        .map_err(|error| AcpError::DecodeResult(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID_RESPONSE: &str = r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{"loadSession":true,"promptCapabilities":{"image":true,"audio":false},"sessionCapabilities":{"list":{},"resume":{}}}}}"#;

    #[test]
    fn initialize_params_default_matches_schema_wire_shape() {
        let params = InitializeParams::new();
        assert_eq!(params.protocol_version, 1);
        assert_eq!(params.client_capabilities, serde_json::json!({}));
        assert!(params.client_info.is_none());
        assert!(params.meta.is_none());
        assert_eq!(params, InitializeParams::default());
        assert!(serde_json::to_string(&params)
            .expect("serialize params")
            .contains("protocolVersion"));
    }

    #[test]
    fn initialize_request_line_uses_real_schema_types() {
        let line = initialize_request_line().expect("initialize request");
        let value: serde_json::Value = serde_json::from_str(&line).expect("valid request JSON");
        assert_eq!(value["jsonrpc"], "2.0");
        assert_eq!(value["id"], 1);
        assert_eq!(value["method"], "initialize");
        assert_eq!(value["params"]["protocolVersion"], 1);
    }

    #[test]
    fn serialize_request_line_propagates_serialization_errors() {
        struct FailingRequest;
        impl serde::Serialize for FailingRequest {
            fn serialize<S>(&self, _serializer: S) -> Result<S::Ok, S::Error>
            where
                S: serde::Serializer,
            {
                Err(serde::ser::Error::custom("serialization failed"))
            }
        }
        let error = serialize_request_line(&FailingRequest).expect_err("serialize failure");
        assert!(matches!(error, AcpError::SerializeRequest(_)));
        assert!(error
            .to_string()
            .contains("cannot serialize initialize request"));
        assert!(Error::source(&error).is_some());
    }

    #[test]
    fn decode_valid_result_with_capabilities() {
        let result = decode_initialize_result(VALID_RESPONSE).expect("valid result");
        assert_eq!(result.protocol_version, 1);
        assert!(result.agent_capabilities.load_session);
        assert_eq!(result.agent_capabilities.prompt_capabilities["image"], true);
        assert_eq!(
            result.agent_capabilities.session_capabilities["list"],
            serde_json::json!({})
        );
        assert_eq!(
            result.agent_capabilities.session_capabilities["resume"],
            serde_json::json!({})
        );
        assert!(result.auth_methods.is_empty());
        assert!(result.agent_info.is_none());
        assert!(result.meta.is_none());
    }

    #[test]
    fn decode_minimal_result_defaults_capabilities() {
        let text = r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}"#;
        let result = decode_initialize_result(text).expect("minimal result");
        assert!(!result.agent_capabilities.load_session);
        assert_eq!(
            result.agent_capabilities.prompt_capabilities["image"],
            false
        );
        assert_eq!(result.protocol_version, 1);
        assert_eq!(result.agent_capabilities.mcp_capabilities["http"], false);
        assert!(result.auth_methods.is_empty());
    }

    #[test]
    fn decode_meta_is_projected() {
        let text = r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{"_meta":{"x":1}},"_meta":{"y":2}}}"#;
        let result = decode_initialize_result(text).expect("meta result");
        assert_eq!(
            result.agent_capabilities.meta,
            Some(serde_json::json!({"x":1}))
        );
    }

    #[test]
    fn malformed_json_is_invalid_json_error() {
        let error = decode_initialize_result("not json").expect_err("invalid JSON");
        assert!(matches!(error, AcpError::InvalidJson(_)));
        assert!(error.to_string().contains("invalid initialize JSON"));
        assert!(Error::source(&error).is_some());
    }

    #[test]
    fn non_object_response_is_invalid_envelope() {
        let error = decode_initialize_result("[]").expect_err("array envelope");
        assert!(matches!(error, AcpError::InvalidEnvelope(_)));
        assert!(error.to_string().contains("not an object"));
    }

    #[test]
    fn missing_or_invalid_jsonrpc_is_invalid_envelope() {
        let error = decode_initialize_result(r#"{"id":1,"result":{}}"#).expect_err("no version");
        assert!(matches!(error, AcpError::InvalidEnvelope(_)));
        assert!(error.to_string().contains("jsonrpc version"));
    }

    #[test]
    fn missing_id_is_invalid_envelope() {
        let error =
            decode_initialize_result(r#"{"jsonrpc":"2.0","result":{}}"#).expect_err("no id");
        assert!(matches!(error, AcpError::InvalidEnvelope(_)));
        assert!(error.to_string().contains("missing id"));
    }

    #[test]
    fn unexpected_id_is_rejected() {
        let error = decode_initialize_result(r#"{"jsonrpc":"2.0","id":99,"result":{}}"#)
            .expect_err("id mismatch");
        assert!(matches!(error, AcpError::UnexpectedId));
        assert_eq!(error.to_string(), "initialize response id mismatch");
    }

    #[test]
    fn error_response_is_typed() {
        let error = decode_initialize_result(
            r#"{"jsonrpc":"2.0","id":1,"error":{"code":-1,"message":"bad"}}"#,
        )
        .expect_err("rpc error");
        assert!(matches!(error, AcpError::RpcError(_)));
        assert!(error.to_string().contains("initialize RPC error"));
    }

    #[test]
    fn null_error_is_ignored() {
        let result = decode_initialize_result(
            r#"{"jsonrpc":"2.0","id":1,"error":null,"result":{"protocolVersion":1}}"#,
        )
        .expect("null error");
        assert_eq!(result.protocol_version, 1);
    }

    #[test]
    fn missing_result_is_invalid_envelope() {
        let error = decode_initialize_result(r#"{"jsonrpc":"2.0","id":1}"#).expect_err("no result");
        assert!(matches!(error, AcpError::InvalidEnvelope(_)));
        assert!(error.to_string().contains("missing result"));
    }

    #[test]
    fn invalid_result_payload_is_typed() {
        let error = decode_initialize_result(r#"{"jsonrpc":"2.0","id":1,"result":"bad"}"#)
            .expect_err("bad result");
        assert!(matches!(error, AcpError::InvalidResult(_)));
        assert!(error.to_string().contains("invalid initialize result"));
    }

    #[test]
    fn error_sources_are_none_for_non_json_variants() {
        for error in [
            AcpError::InvalidEnvelope("x".to_owned()),
            AcpError::RpcError("x".to_owned()),
            AcpError::UnexpectedId,
            AcpError::InvalidResult("x".to_owned()),
        ] {
            assert!(Error::source(&error).is_none());
            assert!(!error.to_string().is_empty());
        }
    }

    // ---- session method projections ----

    #[test]
    fn session_new_params_round_trip_keeps_all_schema_fields() {
        let params = SessionNewParams {
            cwd: "/home/dev/project".to_owned(),
            additional_directories: vec!["/home/dev/lib".to_owned()],
            mcp_servers: vec![serde_json::json!({"name": "git"})],
            system_prompt: Some(serde_json::json!({"type": "text", "text": "be concise"})),
            meta: Some(serde_json::json!({"trace": 7})),
        };
        let wire = serde_json::to_string(&params).expect("serialize session new params");
        let value: serde_json::Value = serde_json::from_str(&wire).expect("valid json");
        assert_eq!(value["cwd"], "/home/dev/project");
        assert_eq!(value["additionalDirectories"][0], "/home/dev/lib");
        assert_eq!(value["mcpServers"][0]["name"], "git");
        assert_eq!(value["systemPrompt"]["text"], "be concise");
        assert_eq!(value["_meta"]["trace"], 7);
        let back: SessionNewParams = serde_json::from_str(&wire).expect("deserialize");
        assert_eq!(back, params);
    }

    #[test]
    fn session_new_params_omits_empty_and_none_fields() {
        let params = SessionNewParams {
            cwd: "/".to_owned(),
            additional_directories: Vec::new(),
            mcp_servers: Vec::new(),
            system_prompt: None,
            meta: None,
        };
        let value = serde_json::to_value(&params).expect("serialize");
        // `mcpServers` is always emitted (some agents reject its absence).
        assert_eq!(value, serde_json::json!({"cwd": "/", "mcpServers": []}));
    }

    #[test]
    fn session_new_result_round_trip_keeps_session_id() {
        let result = SessionNewResult {
            session_id: "sess-42".to_owned(),
            modes: Some(serde_json::json!({"currentModeId": "ask"})),
            config_options: Some(vec![serde_json::json!({"configId": "model"})]),
            meta: Some(serde_json::json!({"k": 1})),
        };
        let wire = serde_json::to_value(&result).expect("serialize");
        assert_eq!(wire["sessionId"], "sess-42");
        assert_eq!(wire["modes"]["currentModeId"], "ask");
        assert_eq!(wire["configOptions"][0]["configId"], "model");
        assert_eq!(wire["_meta"]["k"], 1);
        let back: SessionNewResult = serde_json::from_value(wire).expect("deserialize");
        assert_eq!(back, result);
    }

    #[test]
    fn session_new_result_deserializes_minimal_wire() {
        let result: SessionNewResult =
            serde_json::from_str(r#"{"sessionId":"s1"}"#).expect("minimal new session result");
        assert_eq!(result.session_id, "s1");
        assert!(result.modes.is_none());
        assert!(result.config_options.is_none());
        assert!(result.meta.is_none());
    }

    #[test]
    fn session_prompt_params_round_trip_preserves_content_blocks() {
        let params = SessionPromptParams {
            session_id: "s1".to_owned(),
            prompt: vec![
                serde_json::json!({"type": "text", "text": "hello"}),
                serde_json::json!({"type": "resource_link", "uri": "file:///x"}),
            ],
            meta: None,
        };
        let wire = serde_json::to_value(&params).expect("serialize");
        assert_eq!(wire["sessionId"], "s1");
        assert_eq!(wire["prompt"][0]["type"], "text");
        assert_eq!(wire["prompt"][1]["type"], "resource_link");
        assert!(wire.get("_meta").is_none());
        let back: SessionPromptParams = serde_json::from_value(wire).expect("deserialize");
        assert_eq!(back, params);
    }

    #[test]
    fn session_prompt_result_wire_uses_snake_case_stop_reason() {
        for (reason, wire) in [
            (StopReason::EndTurn, "end_turn"),
            (StopReason::MaxTokens, "max_tokens"),
            (StopReason::MaxTurnRequests, "max_turn_requests"),
            (StopReason::Refusal, "refusal"),
            (StopReason::Cancelled, "cancelled"),
        ] {
            let result = SessionPromptResult {
                stop_reason: reason,
                meta: None,
            };
            let value = serde_json::to_value(&result).expect("serialize");
            assert_eq!(value["stopReason"], wire);
            let back: SessionPromptResult = serde_json::from_value(value).expect("deserialize");
            assert_eq!(back, result);
        }
    }

    #[test]
    fn session_cancel_params_round_trip() {
        let params = SessionCancelParams {
            session_id: "s1".to_owned(),
            meta: None,
        };
        let wire = serde_json::to_value(&params).expect("serialize");
        assert_eq!(wire, serde_json::json!({"sessionId": "s1"}));
        let back: SessionCancelParams = serde_json::from_value(wire).expect("deserialize");
        assert_eq!(back, params);
    }

    #[test]
    fn session_notification_text_update_round_trips() {
        let text: serde_json::Value = serde_json::from_str(
            r#"{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"hi"}}"#,
        )
        .expect("text update");
        let wire = serde_json::json!({"sessionId":"s1","update":text});
        let note: SessionNotification = serde_json::from_value(wire.clone()).expect("notification");
        assert_eq!(note.session_id, "s1");
        assert!(
            matches!(&note.update, SessionEventKind::Text(value) if value["content"]["text"] == "hi")
        );
        let back = serde_json::to_value(&note).expect("serialize");
        assert_eq!(back, wire);
    }

    #[test]
    fn session_notification_tool_call_projects_five_elements() {
        let wire = serde_json::json!({
            "sessionId": "s1",
            "update": {
                "sessionUpdate": "tool_call",
                "toolCallId": "tc-1",
                "title": "Read file",
                "name": "read_file",
                "status": "in_progress",
                "rawInput": {"path": "/a"},
                "rawOutput": {"bytes": 12},
                "fdStartedAt": 100,
                "fdFinishedAt": 250
            }
        });
        let note: SessionNotification = serde_json::from_value(wire).expect("notification");
        assert!(matches!(
            &note.update,
            SessionEventKind::ToolCall(call)
                if call.tool_call_id == "tc-1"
                    && call.name.as_deref() == Some("read_file")
                    && call.raw_input.as_ref().expect("input")["path"] == "/a"
                    && call.raw_output.as_ref().expect("output")["bytes"] == 12
                    && call.status == Some(ToolCallStatus::InProgress)
                    && call.fd_started_at == Some(100)
                    && call.fd_finished_at == Some(250)
        ));
    }

    #[test]
    fn session_notification_tool_call_update_variant_is_recognized() {
        let wire = serde_json::json!({
            "sessionId": "s1",
            "update": {
                "sessionUpdate": "tool_call_update",
                "toolCallId": "tc-2",
                "status": "completed",
                "fdStartedAt": 10,
                "fdFinishedAt": 20
            }
        });
        let note: SessionNotification = serde_json::from_value(wire).expect("notification");
        assert!(matches!(
            &note.update,
            SessionEventKind::ToolCall(call)
                if call.session_update == "tool_call_update"
                    && call.tool_call_id == "tc-2"
                    && call.status == Some(ToolCallStatus::Completed)
                    && call.title.is_none()
                    && call.name.is_none()
                    && call.raw_input.is_none()
                    && call.raw_output.is_none()
        ));
        let back = serde_json::to_value(&note).expect("serialize");
        assert_eq!(back["update"]["sessionUpdate"], "tool_call_update");
    }

    #[test]
    fn session_notification_unknown_update_is_preserved_verbatim() {
        let update = serde_json::json!({"sessionUpdate":"plan","plan":{"entries":[1,2]}});
        let wire = serde_json::json!({"sessionId":"s1","update":update});
        let note: SessionNotification = serde_json::from_value(wire.clone()).expect("notification");
        assert!(
            matches!(&note.update, SessionEventKind::Unknown(value) if value["plan"]["entries"][1] == 2)
        );
        let back = serde_json::to_value(&note).expect("serialize");
        assert_eq!(back, wire);
    }

    #[test]
    fn session_notification_malformed_tool_call_falls_back_to_unknown() {
        let update = serde_json::json!({"sessionUpdate":"tool_call","title":"no id"});
        let note: SessionNotification =
            serde_json::from_value(serde_json::json!({"sessionId":"s1","update":update}))
                .expect("notification");
        assert!(
            matches!(&note.update, SessionEventKind::Unknown(value) if value["title"] == "no id")
        );
    }

    #[test]
    fn session_notification_text_chunks_all_recognized() {
        for tag in [
            "user_message_chunk",
            "agent_message_chunk",
            "agent_thought_chunk",
        ] {
            let note: SessionNotification = serde_json::from_value(serde_json::json!({
                "sessionId": "s1",
                "update": {"sessionUpdate": tag, "content": {"type": "text", "text": "x"}}
            }))
            .expect("notification");
            assert!(matches!(note.update, SessionEventKind::Text(_)));
        }
    }

    #[test]
    fn request_permission_params_round_trip() {
        let params = RequestPermissionParams {
            session_id: "s1".to_owned(),
            tool_call: serde_json::json!({"toolCallId":"tc-1","status":"pending"}),
            options: vec![serde_json::json!({
                "optionId":"allow-once","name":"Allow","kind":"allow_once"
            })],
            meta: None,
        };
        let wire = serde_json::to_value(&params).expect("serialize");
        assert_eq!(wire["sessionId"], "s1");
        assert_eq!(wire["toolCall"]["toolCallId"], "tc-1");
        assert_eq!(wire["options"][0]["optionId"], "allow-once");
        let back: RequestPermissionParams = serde_json::from_value(wire).expect("deserialize");
        assert_eq!(back, params);
    }

    #[test]
    fn request_permission_result_round_trip() {
        let result = RequestPermissionResult {
            outcome: serde_json::json!({"outcome":"selected","optionId":"allow-once"}),
            meta: Some(serde_json::json!({"note":"ok"})),
        };
        let wire = serde_json::to_value(&result).expect("serialize");
        assert_eq!(wire["outcome"]["outcome"], "selected");
        assert_eq!(wire["_meta"]["note"], "ok");
        let back: RequestPermissionResult = serde_json::from_value(wire).expect("deserialize");
        assert_eq!(back, result);
    }

    // ---- generic JSON-RPC envelope ----

    #[test]
    fn encode_request_line_builds_valid_envelope() {
        let params = serde_json::json!({"cwd": "/x"});
        let line = encode_request_line("session/new", &params, 7).expect("encode request");
        let value: serde_json::Value = serde_json::from_str(&line).expect("valid json");
        assert_eq!(value["jsonrpc"], "2.0");
        assert_eq!(value["id"], 7);
        assert_eq!(value["method"], "session/new");
        assert_eq!(value["params"], params);
    }

    #[test]
    fn decode_response_with_id_decodes_typed_result() {
        let text = r#"{"jsonrpc":"2.0","id":7,"result":{"sessionId":"s-1"}}"#;
        let result: SessionNewResult = decode_response_with_id(text, 7).expect("decode result");
        assert_eq!(result.session_id, "s-1");
    }

    #[test]
    fn decode_response_with_id_ignores_null_error() {
        let text = r#"{"jsonrpc":"2.0","id":3,"error":null,"result":{"stopReason":"end_turn"}}"#;
        let result: SessionPromptResult = decode_response_with_id(text, 3).expect("decode");
        assert_eq!(result.stop_reason, StopReason::EndTurn);
    }

    #[test]
    fn decode_response_with_id_rejects_malformed_json() {
        let error =
            decode_response_with_id::<SessionNewResult>("nope", 1).expect_err("invalid json");
        assert!(matches!(error, AcpError::InvalidJson(_)));
        assert!(Error::source(&error).is_some());
    }

    #[test]
    fn decode_response_with_id_rejects_non_object() {
        let error = decode_response_with_id::<SessionNewResult>("[]", 1).expect_err("array");
        assert!(matches!(error, AcpError::InvalidEnvelope(msg) if msg.contains("not an object")));
    }

    #[test]
    fn decode_response_with_id_rejects_bad_version() {
        let error = decode_response_with_id::<SessionNewResult>(r#"{"id":1,"result":{}}"#, 1)
            .expect_err("bad version");
        assert!(matches!(error, AcpError::InvalidEnvelope(msg) if msg.contains("jsonrpc version")));
    }

    #[test]
    fn decode_response_with_id_rejects_missing_id() {
        let error =
            decode_response_with_id::<SessionNewResult>(r#"{"jsonrpc":"2.0","result":{}}"#, 1)
                .expect_err("missing id");
        assert!(matches!(error, AcpError::InvalidEnvelope(msg) if msg.contains("missing id")));
    }

    #[test]
    fn decode_response_with_id_rejects_id_mismatch() {
        let error = decode_response_with_id::<SessionNewResult>(
            r#"{"jsonrpc":"2.0","id":2,"result":{}}"#,
            1,
        )
        .expect_err("id mismatch");
        assert!(matches!(error, AcpError::UnexpectedId));
    }

    #[test]
    fn decode_response_with_id_rejects_rpc_error() {
        let error = decode_response_with_id::<SessionNewResult>(
            r#"{"jsonrpc":"2.0","id":1,"error":{"code":-1,"message":"boom"}}"#,
            1,
        )
        .expect_err("rpc error");
        assert!(matches!(error, AcpError::RpcError(_)));
    }

    #[test]
    fn decode_response_with_id_rejects_missing_result() {
        let error = decode_response_with_id::<SessionNewResult>(r#"{"jsonrpc":"2.0","id":1}"#, 1)
            .expect_err("missing result");
        assert!(matches!(error, AcpError::InvalidEnvelope(msg) if msg.contains("missing result")));
    }

    #[test]
    fn decode_result_error_is_typed_and_source_free() {
        let error = decode_response_with_id::<SessionNewResult>(
            r#"{"jsonrpc":"2.0","id":1,"result":"bad"}"#,
            1,
        )
        .expect_err("bad result");
        assert!(matches!(error, AcpError::DecodeResult(_)));
        assert!(error.to_string().contains("cannot decode result"));
        assert!(Error::source(&error).is_none());
    }

    // ---- session/list and session/resume projections ----

    #[test]
    fn session_info_projection_round_trip_asserts_field_values() {
        let entry = SessionInfoProjection {
            session_id: "sess-list-1".to_owned(),
            cwd: Some("/home/dev/project".to_owned()),
        };
        let wire = serde_json::to_value(&entry).expect("serialize session info");
        assert_eq!(wire["sessionId"], "sess-list-1");
        assert_eq!(wire["cwd"], "/home/dev/project");
        assert!(wire.get("title").is_none());
        let back: SessionInfoProjection = serde_json::from_value(wire).expect("deserialize");
        assert_eq!(back.session_id, "sess-list-1");
        assert_eq!(back.cwd.as_deref(), Some("/home/dev/project"));
        assert_eq!(back, entry);

        let no_cwd = SessionInfoProjection {
            session_id: "sess-list-2".to_owned(),
            cwd: None,
        };
        let wire = serde_json::to_value(&no_cwd).expect("serialize no cwd");
        assert_eq!(wire, serde_json::json!({"sessionId": "sess-list-2"}));
        let back: SessionInfoProjection = serde_json::from_value(wire).expect("deserialize");
        assert_eq!(back.session_id, "sess-list-2");
        assert!(back.cwd.is_none());
    }

    #[test]
    fn session_list_result_round_trip_ignores_unknown_fields() {
        let wire = serde_json::json!({
            "sessions": [
                {"sessionId": "sess-a", "cwd": "/a", "title": "invented", "extra": 7},
                {"sessionId": "sess-b"}
            ],
            "unknownTop": true
        });
        let result: SessionListResult = serde_json::from_value(wire).expect("list result");
        assert_eq!(result.sessions.len(), 2);
        assert_eq!(result.sessions[0].session_id, "sess-a");
        assert_eq!(result.sessions[0].cwd.as_deref(), Some("/a"));
        assert_eq!(result.sessions[1].session_id, "sess-b");
        assert!(result.sessions[1].cwd.is_none());

        let back = serde_json::to_value(&result).expect("serialize list result");
        assert_eq!(back["sessions"][0]["sessionId"], "sess-a");
        assert_eq!(back["sessions"][0]["cwd"], "/a");
        assert!(back["sessions"][0].get("title").is_none());
        assert!(back["sessions"][0].get("extra").is_none());
        assert!(back.get("unknownTop").is_none());
        let again: SessionListResult = serde_json::from_value(back).expect("deserialize");
        assert_eq!(again, result);
    }

    #[test]
    fn capability_helpers_recognize_real_non_null_presence_and_reject_absence() {
        // Control group: the real ACP shape uses `{}` (not `true`) for both keys.
        let decoded = decode_initialize_result(VALID_RESPONSE).expect("valid result");
        assert_eq!(
            decoded.agent_capabilities.session_capabilities["list"],
            serde_json::json!({})
        );
        assert_eq!(
            decoded.agent_capabilities.session_capabilities["resume"],
            serde_json::json!({})
        );
        assert!(agent_supports_session_list(&decoded.agent_capabilities));
        assert!(agent_supports_session_resume(&decoded.agent_capabilities));

        // Negative half one: explicit null means unsupported.
        let null_caps = AgentCapabilities {
            session_capabilities: serde_json::json!({"list": null, "resume": null}),
            ..AgentCapabilities::default()
        };
        assert!(!agent_supports_session_list(&null_caps));
        assert!(!agent_supports_session_resume(&null_caps));

        // Negative half two: missing keys are unsupported (not vacuously true).
        let missing_caps = AgentCapabilities {
            session_capabilities: serde_json::json!({}),
            ..AgentCapabilities::default()
        };
        assert!(!agent_supports_session_list(&missing_caps));
        assert!(!agent_supports_session_resume(&missing_caps));

        // Mixed shape: one supported, one not — helpers must stay independent.
        let mixed_caps = AgentCapabilities {
            session_capabilities: serde_json::json!({"list": {}}),
            ..AgentCapabilities::default()
        };
        assert!(agent_supports_session_list(&mixed_caps));
        assert!(!agent_supports_session_resume(&mixed_caps));
    }

    #[test]
    fn session_resume_params_round_trip() {
        let params = SessionResumeParams {
            session_id: "sess-resume-1".to_owned(),
            cwd: Some("/home/dev/project".to_owned()),
        };
        let wire = serde_json::to_value(&params).expect("serialize resume params");
        assert_eq!(wire["sessionId"], "sess-resume-1");
        assert_eq!(wire["cwd"], "/home/dev/project");
        let back: SessionResumeParams = serde_json::from_value(wire).expect("deserialize");
        assert_eq!(back.session_id, "sess-resume-1");
        assert_eq!(back.cwd.as_deref(), Some("/home/dev/project"));
        assert_eq!(back, params);

        let no_cwd = SessionResumeParams {
            session_id: "sess-resume-2".to_owned(),
            cwd: None,
        };
        let wire = serde_json::to_value(&no_cwd).expect("serialize no cwd");
        assert_eq!(wire, serde_json::json!({"sessionId": "sess-resume-2"}));
        let back: SessionResumeParams = serde_json::from_value(wire).expect("deserialize");
        assert_eq!(back, no_cwd);
    }

    #[test]
    fn session_resume_result_reuses_new_session_result_shape() {
        let result: SessionResumeResult = serde_json::from_str(
            r#"{"sessionId":"sess-resume-9","modes":{"currentModeId":"code"}}"#,
        )
        .expect("resume result");
        assert_eq!(result.session_id, "sess-resume-9");
        assert_eq!(
            result.modes,
            Some(serde_json::json!({"currentModeId": "code"}))
        );
        let wire = serde_json::to_value(&result).expect("serialize resume result");
        assert_eq!(wire["sessionId"], "sess-resume-9");
        let back: SessionResumeResult = serde_json::from_value(wire).expect("deserialize");
        assert_eq!(back, result);
    }
}
