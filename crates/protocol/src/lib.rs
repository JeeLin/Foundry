//! Hub↔node wire protocol shapes and frame codec.
//!
//! Field names mirror `docs/architecture/stage0.md` §7 exactly; no ACP field is
//! renamed. `payload` carries an ACP projection as `serde_json::Value` without
//! wrapping it in a second layer of custom semantics.

use std::error::Error;
use std::fmt;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// Default Hub bind address, shared by the Hub listener and the afcli client.
/// One source of truth so the bind side and the connect side cannot drift.
pub const DEFAULT_HUB_BIND: &str = "127.0.0.1:8080";

/// Message types carried by a command frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum Command {
    Hello(HelloPacket),
    Heartbeat(HeartbeatPacket),
    Shutdown,
}

/// Acknowledgement returned by the Hub after a valid hello handshake.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelloAck {
    pub ok: bool,
}

/// Hello handshake body (`node_id + fingerprint + capabilities`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    pub node_id: String,
    pub fingerprint: String,
    pub capabilities: Vec<String>,
}

/// Hello frame plus its device identity proof, packed into one JSON frame.
///
/// The `Hello` wire shape stays unchanged (`node_id + fingerprint +
/// capabilities`); the signature and raw public key live on the packet, not on
/// `Hello` itself. The Hub re-derives `fingerprint`/`node_id` from `public_key`
/// and verifies `signature` over the canonical hello string, so a forged
/// identity cannot be registered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelloPacket {
    pub hello: Hello,
    pub signature: Vec<u8>,
    /// Raw Ed25519 public key bytes (32) used to verify `signature`.
    pub public_key: Vec<u8>,
}

/// Heartbeat body: capabilities are reported here, not inferred from a version.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Heartbeat {
    pub node_id: String,
    pub timestamp: i64,
    pub node_version: String,
    pub capabilities: Vec<String>,
    pub load: serde_json::Value,
    pub sessions: Vec<String>,
}

/// Signed heartbeat proof. The Hub re-derives the node identity from the raw
/// public key and verifies the signature before accepting any status update,
/// so an unregistered peer cannot spoof another `node_id`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeartbeatPacket {
    pub heartbeat: Heartbeat,
    pub signature: Vec<u8>,
    pub public_key: Vec<u8>,
}

/// Errors returned by the frame codec.
#[derive(Debug)]
pub enum ProtocolError {
    /// A frame declared a message type the protocol does not know.
    UnknownType,
    /// Serialization to JSON failed.
    Encode(serde_json::Error),
    /// Input was not valid JSON or did not match the requested shape.
    Decode(serde_json::Error),
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownType => f.write_str("unknown protocol message type"),
            Self::Encode(err) => write!(f, "protocol encode failed: {err}"),
            Self::Decode(err) => write!(f, "protocol decode failed: {err}"),
        }
    }
}

impl Error for ProtocolError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Encode(err) | Self::Decode(err) => Some(err),
            Self::UnknownType => None,
        }
    }
}

/// Encode a serializable value as a JSON frame string.
pub fn encode<T: Serialize>(value: &T) -> Result<String, ProtocolError> {
    serde_json::to_string(value).map_err(ProtocolError::Encode)
}

/// Decode a JSON frame string into the requested type.
///
/// Invalid JSON produces `Decode`. An unknown `command` tag produces
/// `UnknownType` so the caller can ignore the frame without panicking. The set
/// of known tags comes from serde's own enum derive (no second hardcoded list):
/// serde reports an unknown variant with a message beginning `unknown variant`.
pub fn decode<T: DeserializeOwned>(input: &str) -> Result<T, ProtocolError> {
    let json: serde_json::Value = serde_json::from_str(input).map_err(ProtocolError::Decode)?;
    serde_json::from_value(json).map_err(|error| {
        if error.to_string().starts_with("unknown variant") {
            ProtocolError::UnknownType
        } else {
            ProtocolError::Decode(error)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_hello() -> Hello {
        Hello {
            node_id: "node-a".to_owned(),
            fingerprint: "a1b2c3d4".to_owned(),
            capabilities: vec!["acp".to_owned()],
        }
    }

    fn sample_heartbeat() -> Heartbeat {
        Heartbeat {
            node_id: "node-a".to_owned(),
            timestamp: 1_700_000_000,
            node_version: "0.2.0".to_owned(),
            capabilities: vec!["acp".to_owned(), "session/list".to_owned()],
            load: serde_json::json!({ "cpu": 0.25 }),
            sessions: vec!["s1".to_owned()],
        }
    }

    #[test]
    fn hello_round_trip() {
        let hello = sample_hello();
        let frame = encode(&hello).expect("encode hello");
        let decoded: Hello = decode(&frame).expect("decode hello");
        assert_eq!(decoded, hello);
    }

    #[test]
    fn heartbeat_round_trip() {
        let heartbeat = sample_heartbeat();
        let frame = encode(&heartbeat).expect("encode heartbeat");
        let decoded: Heartbeat = decode(&frame).expect("decode heartbeat");
        assert_eq!(decoded, heartbeat);
    }

    fn sample_hello_packet() -> HelloPacket {
        HelloPacket {
            hello: sample_hello(),
            signature: vec![0xde, 0xad, 0xbe, 0xef, 0x00, 0x7f],
            public_key: vec![0x01; 32],
        }
    }

    fn sample_heartbeat_packet() -> HeartbeatPacket {
        HeartbeatPacket {
            heartbeat: sample_heartbeat(),
            signature: vec![0xca, 0xfe, 0xba, 0xbe, 0x00, 0x7f],
            public_key: vec![0x01; 32],
        }
    }

    #[test]
    fn heartbeat_packet_round_trip() {
        let packet = sample_heartbeat_packet();
        let frame = encode(&packet).expect("encode heartbeat packet");
        let decoded: HeartbeatPacket = decode(&frame).expect("decode heartbeat packet");
        assert_eq!(decoded, packet);
    }

    #[test]
    fn hello_packet_round_trip() {
        let packet = sample_hello_packet();
        let frame = encode(&packet).expect("encode hello packet");
        let decoded: HelloPacket = decode(&frame).expect("decode hello packet");
        assert_eq!(decoded, packet);
        assert_eq!(decoded.signature, packet.signature);
    }

    #[test]
    fn command_round_trip() {
        for command in [
            Command::Hello(sample_hello_packet()),
            Command::Heartbeat(sample_heartbeat_packet()),
            Command::Shutdown,
        ] {
            let frame = encode(&command).expect("encode command");
            let decoded: Command = decode(&frame).expect("decode command");
            assert_eq!(decoded, command);
        }
    }

    #[test]
    fn unknown_type_is_error_not_panic() {
        let result: Result<Command, ProtocolError> = decode(r#"{"command":"__unknown__"}"#);
        let error = result.expect_err("unknown command must fail");
        assert_eq!(error.to_string(), "unknown protocol message type");
        assert!(Error::source(&error).is_none());
    }

    #[test]
    fn non_string_command_is_decode_error() {
        let result: Result<Command, ProtocolError> = decode(r#"{"command":42}"#);
        let error = result.expect_err("non-string command must fail");
        assert!(matches!(error, ProtocolError::Decode(_)));
    }

    #[test]
    fn invalid_json_is_decode_error() {
        let result: Result<Hello, ProtocolError> = decode("not json");
        let error = result.expect_err("invalid JSON must fail");
        assert!(error.to_string().contains("protocol decode failed"));
        assert!(Error::source(&error).is_some());
    }

    #[test]
    fn shape_mismatch_is_decode_error() {
        let result: Result<Hello, ProtocolError> = decode(r#"{"node_id":42}"#);
        let error = result.expect_err("shape mismatch must fail");
        assert!(error.to_string().contains("protocol decode failed"));
        assert!(Error::source(&error).is_some());
    }

    struct AlwaysFails;

    impl Serialize for AlwaysFails {
        fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
            Err(serde::ser::Error::custom("cannot serialize"))
        }
    }

    #[test]
    fn display_and_source_cover_all_error_variants() {
        let unknown = ProtocolError::UnknownType;
        assert_eq!(unknown.to_string(), "unknown protocol message type");
        assert!(Error::source(&unknown).is_none());

        let encode_err = encode(&AlwaysFails).expect_err("serialize must fail");
        assert!(encode_err.to_string().contains("protocol encode failed"));
        assert!(Error::source(&encode_err).is_some());

        let decode_err = decode::<Hello>("bad").expect_err("deserialize must fail");
        assert!(decode_err.to_string().contains("protocol decode failed"));
        assert!(Error::source(&decode_err).is_some());
    }

    #[test]
    fn encode_error_is_propagated() {
        let error = encode(&AlwaysFails).expect_err("serialize must fail");
        assert!(error.to_string().contains("protocol encode failed"));
        assert!(Error::source(&error).is_some());
    }
}
