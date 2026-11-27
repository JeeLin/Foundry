//! Hub↔node wire protocol shapes and frame codec.
//!
//! Field names mirror `docs/architecture/stage0.md` §7 exactly; no ACP field is
//! renamed. `payload` carries an ACP projection as `serde_json::Value` without
//! wrapping it in a second layer of custom semantics.

use std::error::Error;
use std::fmt;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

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

/// Three logical channels; behavior contract only (阶段 0 可在单条 WebSocket 上多路复用).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    Control,
    Data,
    Bulk,
}

/// Event kinds carried by an event frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Heartbeat {
        heartbeat: Heartbeat,
    },
    Session {
        session_id: String,
        payload: serde_json::Value,
    },
}

/// Hub → node command frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandEnvelope {
    pub node_id: String,
    pub command: Command,
    pub payload: serde_json::Value,
}

/// node → Hub event frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventEnvelope {
    pub node_id: String,
    pub channel: Channel,
    pub seq: Option<u64>,
    pub payload: serde_json::Value,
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

/// Return the unique channel key `"{node_id}/{channel}"`.
pub fn channel_key(node_id: &str, channel: Channel) -> String {
    format!(
        "{node_id}/{}",
        match channel {
            Channel::Control => "control",
            Channel::Data => "data",
            Channel::Bulk => "bulk",
        }
    )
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
    fn command_envelope_round_trip() {
        for command in [
            Command::Hello(sample_hello_packet()),
            Command::Heartbeat(sample_heartbeat_packet()),
            Command::Shutdown,
        ] {
            let envelope = CommandEnvelope {
                node_id: "node-a".to_owned(),
                command,
                payload: serde_json::json!({ "reason": "bye" }),
            };
            let frame = encode(&envelope).expect("encode command envelope");
            let decoded: CommandEnvelope = decode(&frame).expect("decode command envelope");
            assert_eq!(decoded, envelope);
        }
    }

    #[test]
    fn event_round_trip() {
        for event in [
            Event::Heartbeat {
                heartbeat: sample_heartbeat(),
            },
            Event::Session {
                session_id: "s1".to_owned(),
                payload: serde_json::json!({ "text": "hi" }),
            },
        ] {
            let frame = encode(&event).expect("encode event");
            let decoded: Event = decode(&frame).expect("decode event");
            assert_eq!(decoded, event);
        }
    }

    #[test]
    fn event_envelope_round_trip_with_and_without_seq() {
        for seq in [Some(42_u64), None] {
            let envelope = EventEnvelope {
                node_id: "node-a".to_owned(),
                channel: Channel::Data,
                seq,
                payload: serde_json::json!({ "text": "hi" }),
            };
            let frame = encode(&envelope).expect("encode event envelope");
            let decoded: EventEnvelope = decode(&frame).expect("decode event envelope");
            assert_eq!(decoded, envelope);
        }
        let without_seq: EventEnvelope = decode(r#"{"node_id":"n","channel":"data","payload":{}}"#)
            .expect("missing seq decodes as None");
        assert_eq!(without_seq.seq, None);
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

    #[test]
    fn channel_key_is_unique_per_node_and_channel() {
        let mut keys = std::collections::HashSet::new();
        for node in ["node-a", "node-b"] {
            for channel in [Channel::Control, Channel::Data, Channel::Bulk] {
                let key = channel_key(node, channel);
                assert!(keys.insert(key.clone()), "duplicate key: {key}");
                let expected = format!(
                    "{}/{}",
                    node,
                    match channel {
                        Channel::Control => "control",
                        Channel::Data => "data",
                        Channel::Bulk => "bulk",
                    }
                );
                assert_eq!(key, expected);
            }
        }
        assert_eq!(keys.len(), 6);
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
