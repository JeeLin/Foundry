//! Hub↔node wire protocol shapes and frame codec.
//!
//! Field names mirror `docs/architecture/stage0.md` §7 exactly; no ACP field is
//! renamed. `payload` carries an ACP projection as `serde_json::Value` without
//! wrapping it in a second layer of custom semantics.

use std::error::Error;
use std::fmt;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// Default Hub bind address, shared by the Hub listener and the fsnode client.
/// One source of truth so the bind side and the connect side cannot drift.
pub const DEFAULT_HUB_BIND: &str = "0.0.0.0:8080";

/// Seconds between node heartbeats. Shared by the node sender and the Hub
/// online-offline detector so the two cannot drift apart.
pub const HEARTBEAT_INTERVAL_SECS: u64 = 15;

/// Errors from converting the system clock to a Unix-millisecond timestamp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClockError {
    BeforeEpoch,
    OutOfRange,
}

impl fmt::Display for ClockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BeforeEpoch => f.write_str("system clock before Unix epoch"),
            Self::OutOfRange => f.write_str("timestamp out of i64 range"),
        }
    }
}

impl Error for ClockError {}

/// Convert a point in time to Unix milliseconds, with a typed error on clock
/// failure. Taking the time as a parameter keeps both error branches testable.
pub fn millis_since_epoch(time: std::time::SystemTime) -> Result<i64, ClockError> {
    let duration = time
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| ClockError::BeforeEpoch)?;
    i64::try_from(duration.as_millis()).map_err(|_| ClockError::OutOfRange)
}

/// Current Unix time in milliseconds, with a typed error on clock failure.
/// Shared by the Hub (hello timestamps) and fsnode (heartbeat timestamps) so the
/// conversion has one implementation.
pub fn now_millis() -> Result<i64, ClockError> {
    millis_since_epoch(std::time::SystemTime::now())
}

/// Message types carried by a command frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum Command {
    Hello(HelloPacket),
    Heartbeat(HeartbeatPacket),
    /// node → Hub: redeem a one-time join token for first-time admission.
    Join(JoinRequest),
    /// Hub → node: answer to a join request. The wire frame carries the same
    /// `command` tag as every other command so peers can dispatch uniformly.
    JoinAck(JoinAckPacket),
    /// Hub → node: ask the node to (re)scan ACP agents, optionally testing a
    /// manually supplied binary path.
    ScanAgents(ScanAgentsRequest),
    /// node → Hub: signed scan results for one agent on one node.
    AgentScanReport(AgentScanReportPacket),
    /// Hub → node: open a new session for an agent in a working directory.
    SessionNew {
        session_id: String,
        agent_bin: String,
        cwd: String,
    },
    /// Hub → node: send a prompt into an existing session.
    SessionPrompt {
        session_id: String,
        text: String,
    },
    /// Hub → node: cancel the in-flight turn of a session.
    SessionCancel {
        session_id: String,
    },
    /// Hub → node: close and tear down a session.
    SessionClose {
        session_id: String,
    },
    /// Hub → node: list an agent's existing ACP sessions (id + cwd only).
    SessionList {
        agent_id: String,
    },
    /// Hub → node: resume an agent session. `agent_session_id` is the agent's
    /// own id; `session_id` is the Hub-created session id that the node must
    /// use as the key for every subsequent frame, so both sides agree.
    SessionResume {
        session_id: String,
        agent_id: String,
        agent_session_id: String,
        cwd: Option<String>,
    },
    /// node → Hub: one append-only session event. `fd_*` timestamps mirror the
    /// `event` table in storage; `None` means the duration is unknown and must
    /// never be fabricated by the receiver.
    SessionEvent {
        session_id: String,
        seq: u64,
        kind: String,
        payload_json: String,
        fd_started_at: Option<i64>,
        fd_finished_at: Option<i64>,
    },
    /// node → Hub: session state transition.
    SessionState {
        session_id: String,
        state: String,
    },
    /// Hub → node: ask a node to download and apply a new fsnode version.
    /// `download_url` is deliberately opaque here — the protocol layer never
    /// validates it; the worker rejects unsafe schemes before fetching (see
    /// the node update task).
    UpdateRequest {
        version: String,
        download_url: String,
        sha256: String,
    },
    /// node → Hub: progress of an in-flight update. `node_id` comes from the
    /// connection's hello, never from the frame's self-report, matching the
    /// same-origin rule used by `SessionEventReport`.
    UpdateStatus {
        node_id: String,
        phase: String,
        error: Option<String>,
    },
    Shutdown,
}

/// Join request carrying the raw one-time token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinRequest {
    pub token: String,
}

/// Hub's answer to a join request. Rejections use one common message so an
/// attacker cannot distinguish an unknown token from an already-used one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinAckPacket {
    pub ok: bool,
    pub error: Option<String>,
}

/// Hub → node scan request. `bin` is the手填 bin path; `None` means scan the
/// compiled-in support list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanAgentsRequest {
    pub agent_id: String,
    pub bin: Option<String>,
}

/// node → Hub scan result. Fields mirror the `agent_scan` DDL in storage; the
/// signature and public key reuse the device-identity proof path so a forged
/// node cannot inject statuses for someone else.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentScanReportPacket {
    pub node_id: String,
    pub agent_id: String,
    pub state: AgentState,
    pub capabilities: Vec<String>,
    pub note: Option<String>,
    pub detected_bin: Option<String>,
    pub is_custom: bool,
    pub scanned_at: i64,
    pub signature: Vec<u8>,
    pub public_key: Vec<u8>,
}

/// Three-state result of the 2-second `initialize` probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentState {
    Missing,
    Unavailable,
    Ready,
}

impl AgentState {
    /// Stable wire string stored in `agent_scan.state`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Unavailable => "unavailable",
            Self::Ready => "ready",
        }
    }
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

    fn sample_scan_request() -> ScanAgentsRequest {
        ScanAgentsRequest {
            agent_id: "dsh".to_owned(),
            bin: Some("/usr/local/bin/dsh".to_owned()),
        }
    }

    fn sample_scan_report() -> AgentScanReportPacket {
        AgentScanReportPacket {
            node_id: "node-a".to_owned(),
            agent_id: "dsh".to_owned(),
            state: AgentState::Ready,
            capabilities: vec!["session/list".to_owned(), "session/resume".to_owned()],
            note: None,
            detected_bin: Some("/usr/local/bin/dsh".to_owned()),
            is_custom: true,
            scanned_at: 1_700_000_000,
            signature: vec![0x11; 16],
            public_key: vec![0x01; 32],
        }
    }

    #[test]
    fn scan_request_round_trip() {
        let request = sample_scan_request();
        let frame = encode(&request).expect("encode scan request");
        let decoded: ScanAgentsRequest = decode(&frame).expect("decode scan request");
        assert_eq!(decoded, request);
    }

    #[test]
    fn scan_report_round_trip_and_state_strings() {
        let report = sample_scan_report();
        let frame = encode(&report).expect("encode scan report");
        let decoded: AgentScanReportPacket = decode(&frame).expect("decode scan report");
        assert_eq!(decoded, report);
        assert_eq!(AgentState::Missing.as_str(), "missing");
        assert_eq!(AgentState::Unavailable.as_str(), "unavailable");
        assert_eq!(AgentState::Ready.as_str(), "ready");
        let state_frame = encode(&AgentState::Ready).expect("encode state");
        assert_eq!(state_frame, r#""ready""#);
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
            Command::Join(JoinRequest {
                token: "join-token".to_owned(),
            }),
            Command::JoinAck(JoinAckPacket {
                ok: true,
                error: None,
            }),
            Command::ScanAgents(sample_scan_request()),
            Command::AgentScanReport(sample_scan_report()),
            Command::UpdateRequest {
                version: "0.9.0".to_owned(),
                download_url: "https://example.test/fsnode-0.9.0".to_owned(),
                sha256: "deadbeef".to_owned(),
            },
            Command::UpdateStatus {
                node_id: "node-a".to_owned(),
                phase: "downloading".to_owned(),
                error: None,
            },
            Command::Shutdown,
        ] {
            let frame = encode(&command).expect("encode command");
            let decoded: Command = decode(&frame).expect("decode command");
            assert_eq!(decoded, command);
        }
    }

    #[test]
    fn join_command_wire_shape_and_ack_round_trip() {
        let frame = encode(&Command::Join(JoinRequest {
            token: "raw-token".to_owned(),
        }))
        .expect("encode join command");
        assert_eq!(
            frame, r#"{"command":"join","token":"raw-token"}"#,
            "Join must use snake_case tag and keep the existing wire shape"
        );
        let decoded: Command = decode(&frame).expect("decode join command");
        assert_eq!(
            decoded,
            Command::Join(JoinRequest {
                token: "raw-token".to_owned()
            })
        );

        for ack in [
            JoinAckPacket {
                ok: true,
                error: None,
            },
            JoinAckPacket {
                ok: false,
                error: Some("invalid or used join token".to_owned()),
            },
        ] {
            let expected = ack.clone();
            let frame = encode(&Command::JoinAck(ack)).expect("encode join ack");
            assert!(
                frame.contains(r#""command":"join_ack""#),
                "join_ack frame must carry the command tag: {frame}"
            );
            let decoded: Command = decode(&frame).expect("decode join ack");
            assert_eq!(decoded, Command::JoinAck(expected));
        }
    }

    #[test]
    fn session_command_wire_tags_and_round_trip() {
        // (command, command tag, exact wire frame). Exact frames pin both the
        // snake_case tag and every field name, so a missing tag or a renamed
        // field turns this test red (same regression class as JoinAck).
        let cases: Vec<(Command, &str, &str)> = vec![
            (
                Command::SessionNew {
                    session_id: "s1".to_owned(),
                    agent_bin: "dsh".to_owned(),
                    cwd: "/work".to_owned(),
                },
                "session_new",
                r#"{"command":"session_new","session_id":"s1","agent_bin":"dsh","cwd":"/work"}"#,
            ),
            (
                Command::SessionPrompt {
                    session_id: "s1".to_owned(),
                    text: "hello".to_owned(),
                },
                "session_prompt",
                r#"{"command":"session_prompt","session_id":"s1","text":"hello"}"#,
            ),
            (
                Command::SessionCancel {
                    session_id: "s1".to_owned(),
                },
                "session_cancel",
                r#"{"command":"session_cancel","session_id":"s1"}"#,
            ),
            (
                Command::SessionClose {
                    session_id: "s1".to_owned(),
                },
                "session_close",
                r#"{"command":"session_close","session_id":"s1"}"#,
            ),
            (
                Command::SessionList {
                    agent_id: "dsh".to_owned(),
                },
                "session_list",
                r#"{"command":"session_list","agent_id":"dsh"}"#,
            ),
            (
                Command::SessionResume {
                    session_id: "hub-s-42".to_owned(),
                    agent_id: "dsh".to_owned(),
                    agent_session_id: "agent-s-42".to_owned(),
                    cwd: Some("/work/project".to_owned()),
                },
                "session_resume",
                r#"{"command":"session_resume","session_id":"hub-s-42","agent_id":"dsh","agent_session_id":"agent-s-42","cwd":"/work/project"}"#,
            ),
            (
                Command::SessionResume {
                    session_id: "hub-s-43".to_owned(),
                    agent_id: "dsh".to_owned(),
                    agent_session_id: "agent-s-43".to_owned(),
                    cwd: None,
                },
                "session_resume",
                r#"{"command":"session_resume","session_id":"hub-s-43","agent_id":"dsh","agent_session_id":"agent-s-43","cwd":null}"#,
            ),
            (
                Command::SessionEvent {
                    session_id: "s1".to_owned(),
                    seq: 7,
                    kind: "agent_message".to_owned(),
                    payload_json: "{}".to_owned(),
                    fd_started_at: Some(1_700_000_000),
                    fd_finished_at: Some(1_700_000_001),
                },
                "session_event",
                r#"{"command":"session_event","session_id":"s1","seq":7,"kind":"agent_message","payload_json":"{}","fd_started_at":1700000000,"fd_finished_at":1700000001}"#,
            ),
            (
                Command::SessionState {
                    session_id: "s1".to_owned(),
                    state: "working".to_owned(),
                },
                "session_state",
                r#"{"command":"session_state","session_id":"s1","state":"working"}"#,
            ),
        ];

        for (command, tag, expected_frame) in cases {
            let frame = encode(&command).expect("encode session command");
            assert!(
                frame.contains(&format!(r#""command":"{tag}""#)),
                "{tag} frame must carry the command tag: {frame}"
            );
            assert_eq!(frame, expected_frame, "{tag} wire shape must stay exact");
            let decoded: Command = decode(&frame).expect("decode session command");
            assert_eq!(decoded, command);
        }

        // Missing fd_ timestamps stay null and round-trip as None: the receiver
        // must never fabricate a duration the node did not report.
        let without_timestamps = Command::SessionEvent {
            session_id: "s1".to_owned(),
            seq: 8,
            kind: "agent_message".to_owned(),
            payload_json: "{}".to_owned(),
            fd_started_at: None,
            fd_finished_at: None,
        };
        let frame = encode(&without_timestamps).expect("encode session event without timestamps");
        assert!(
            frame.contains(r#""fd_started_at":null"#) && frame.contains(r#""fd_finished_at":null"#),
            "missing fd_ timestamps must stay null: {frame}"
        );
        let decoded: Command = decode(&frame).expect("decode session event without timestamps");
        assert_eq!(decoded, without_timestamps);
    }

    #[test]
    fn update_command_wire_tags_and_round_trip() {
        // Exact frames pin the snake_case tags and every field name/value. The
        // protocol layer never inspects `download_url` — an unsafe scheme must
        // survive the round trip byte-for-byte so the worker (not serde) is the
        // single place that rejects it.
        let cases: Vec<(Command, &str, &str)> = vec![
            (
                Command::UpdateRequest {
                    version: "0.9.0".to_owned(),
                    download_url: "https://example.test/fsnode-0.9.0".to_owned(),
                    sha256: "deadbeef".to_owned(),
                },
                "update_request",
                r#"{"command":"update_request","version":"0.9.0","download_url":"https://example.test/fsnode-0.9.0","sha256":"deadbeef"}"#,
            ),
            (
                Command::UpdateRequest {
                    version: "0.9.0".to_owned(),
                    download_url: "file:///etc/passwd".to_owned(),
                    sha256: "deadbeef".to_owned(),
                },
                "update_request",
                r#"{"command":"update_request","version":"0.9.0","download_url":"file:///etc/passwd","sha256":"deadbeef"}"#,
            ),
            (
                Command::UpdateStatus {
                    node_id: "node-a".to_owned(),
                    phase: "downloading".to_owned(),
                    error: None,
                },
                "update_status",
                r#"{"command":"update_status","node_id":"node-a","phase":"downloading","error":null}"#,
            ),
            (
                Command::UpdateStatus {
                    node_id: "node-b".to_owned(),
                    phase: "error".to_owned(),
                    error: Some("sha256 mismatch".to_owned()),
                },
                "update_status",
                r#"{"command":"update_status","node_id":"node-b","phase":"error","error":"sha256 mismatch"}"#,
            ),
        ];

        for (command, tag, expected_frame) in cases {
            let frame = encode(&command).expect("encode update command");
            assert!(
                frame.contains(&format!(r#""command":"{tag}""#)),
                "{tag} frame must carry the command tag: {frame}"
            );
            assert_eq!(frame, expected_frame, "{tag} wire shape must stay exact");
            let decoded: Command = decode(&frame).expect("decode update command");
            assert_eq!(decoded, command);
        }
    }

    #[test]
    fn unknown_type_is_error_not_panic() {
        let result: Result<Command, ProtocolError> = decode(r#"{"command":"__unknown__"}"#);
        let error = result.expect_err("unknown command must fail");
        assert_eq!(error.to_string(), "unknown protocol message type");
        assert!(Error::source(&error).is_none());

        // A session-shaped but unknown tag is ignored the same way, never a panic.
        let unknown_session: Result<Command, ProtocolError> =
            decode(r#"{"command":"session_unknown"}"#);
        assert!(matches!(unknown_session, Err(ProtocolError::UnknownType)));

        // A future-looking unknown tag carrying session fields is ignored too:
        // serde rejects the tag before any field is interpreted, so the frame
        // cannot crash the decoder or leak into a known command.
        let unknown_with_fields: Result<Command, ProtocolError> =
            decode(r#"{"command":"session_list_next","agent_id":"dsh","cwd":"/work"}"#);
        assert!(matches!(
            unknown_with_fields,
            Err(ProtocolError::UnknownType)
        ));

        // An unknown update-shaped tag is ignored the same way — adding the two
        // update variants must not make a future/unknown update command decode
        // into a known one or crash the decoder.
        let unknown_update: Result<Command, ProtocolError> =
            decode(r#"{"command":"update_rollback","version":"1.0.0"}"#);
        assert!(matches!(unknown_update, Err(ProtocolError::UnknownType)));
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
    fn millis_since_epoch_covers_success_and_clock_errors() {
        let epoch = std::time::UNIX_EPOCH;
        assert_eq!(super::millis_since_epoch(epoch).expect("epoch"), 0);
        let later = epoch + std::time::Duration::from_millis(1500);
        assert_eq!(super::millis_since_epoch(later).expect("later"), 1500);

        let before = epoch - std::time::Duration::from_secs(1);
        assert_eq!(
            super::millis_since_epoch(before).expect_err("before epoch"),
            ClockError::BeforeEpoch
        );
        let too_large = epoch + std::time::Duration::from_millis(u64::MAX);
        assert_eq!(
            super::millis_since_epoch(too_large).expect_err("out of range"),
            ClockError::OutOfRange
        );
        assert_eq!(
            ClockError::BeforeEpoch.to_string(),
            "system clock before Unix epoch"
        );
        assert_eq!(
            ClockError::OutOfRange.to_string(),
            "timestamp out of i64 range"
        );
    }

    #[test]
    fn now_millis_returns_a_monotonic_timestamp() {
        let before = millis_since_epoch(std::time::SystemTime::now()).expect("before");
        let now = super::now_millis().expect("now");
        let after = millis_since_epoch(std::time::SystemTime::now()).expect("after");
        assert!(
            before <= now && now <= after,
            "now_millis must land around the current time: {before} <= {now} <= {after}"
        );
    }
}
