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
    pub protocol_version: u16,
    pub agent_capabilities: AgentCapabilities,
    pub auth_methods: Vec<serde_json::Value>,
    pub agent_info: Option<serde_json::Value>,
    #[serde(rename = "_meta")]
    pub meta: Option<serde_json::Value>,
}

/// Projection of `agent_client_protocol_schema::v1::AgentCapabilities`.
///
/// Only fields needed for the page's capability-based buttons are projected.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentCapabilities {
    pub load_session: bool,
    pub prompt_capabilities: serde_json::Value,
    pub session_capabilities: serde_json::Value,
    pub mcp_capabilities: serde_json::Value,
    pub auth: serde_json::Value,
    #[serde(rename = "_meta")]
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
    let expected_id = serde_json::json!(INITIALIZE_REQUEST_ID);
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
    InitializeResult {
        protocol_version: schema.protocol_version.as_u16(),
        agent_capabilities: project_capabilities(&schema.agent_capabilities),
        auth_methods: Vec::new(),
        agent_info: None,
        meta: None,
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
}
