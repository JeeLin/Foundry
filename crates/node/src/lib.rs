//! `afcli` node process: device identity, hub connection and heartbeat loop.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use identity::KeyPair;
use protocol::{Command, Heartbeat, HeartbeatPacket, Hello, HelloPacket};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

/// Errors reported by the node process.
#[derive(Debug)]
pub enum NodeError {
    /// Device key or hello packet could not be built.
    Identity(String),
    /// Hub address or URL was malformed.
    Address(String),
    /// WebSocket connection or frame I/O failed.
    Transport(String),
    /// Frame encoding or decoding failed.
    Protocol(String),
}

impl std::fmt::Display for NodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Identity(msg)
            | Self::Address(msg)
            | Self::Transport(msg)
            | Self::Protocol(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for NodeError {}

impl From<protocol::ProtocolError> for NodeError {
    fn from(error: protocol::ProtocolError) -> Self {
        Self::Protocol(error.to_string())
    }
}

impl From<identity::IdentityError> for NodeError {
    fn from(error: identity::IdentityError) -> Self {
        Self::Identity(error.to_string())
    }
}

/// Build a signed hello packet from a device keypair.
pub fn build_hello(
    key_pair: &KeyPair,
    capabilities: Vec<String>,
) -> Result<HelloPacket, NodeError> {
    let vk = key_pair.public_key();
    let node_id = identity::node_id(&vk);
    let fingerprint = identity::fingerprint(&vk);
    let msg = identity::canonical_hello(&node_id, &fingerprint, &capabilities);
    let signature = identity::sign(key_pair, msg.as_bytes());
    Ok(HelloPacket {
        hello: Hello {
            node_id,
            fingerprint,
            capabilities,
        },
        signature: identity::signature_bytes(&signature),
        public_key: identity::public_key_bytes(&vk),
    })
}

/// Build a WebSocket URL from a `host:port` bind address.
pub fn hub_url(bind: &str) -> Result<String, NodeError> {
    let addr: std::net::SocketAddr = bind
        .parse()
        .map_err(|e| NodeError::Address(format!("invalid hub bind {bind}: {e}")))?;
    if addr.ip().is_unspecified() {
        return Err(NodeError::Address(format!(
            "hub bind {bind} must be a concrete address"
        )));
    }
    Ok(format!("ws://{bind}"))
}

/// Resolve the hub URL from a `AFHUB_BIND`-style lookup, falling back to the
/// loopback default. The lookup is injected so every branch is testable without
/// mutating process-wide environment state.
pub fn hub_url_from(
    get_bind: impl FnOnce(&str) -> Result<String, std::env::VarError>,
) -> Result<String, NodeError> {
    match get_bind("AFHUB_BIND") {
        Ok(bind) => hub_url(&bind),
        Err(std::env::VarError::NotPresent) => hub_url(protocol::DEFAULT_HUB_BIND),
        Err(error) => Err(NodeError::Address(format!(
            "invalid AFHUB_BIND environment value: {error}"
        ))),
    }
}

/// Open a WebSocket connection to the hub.
pub async fn connect(
    url: &str,
) -> Result<WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>, NodeError> {
    let (stream, _response) = tokio_tungstenite::connect_async(url)
        .await
        .map_err(|error| NodeError::Transport(format!("cannot connect to {url}: {error}")))?;
    Ok(stream)
}

/// Build the signed heartbeat frame sent at each interval tick.
/// Decode and validate a hello acknowledgement frame.
///
/// Keeping this small parser in the library gives tests a stable entry point
/// for the ack contract without depending on the binary's `main` wiring.
pub fn parse_hello_ack(text: &str) -> Result<(), NodeError> {
    let ack: protocol::HelloAck = protocol::decode(text)?;
    if ack.ok {
        Ok(())
    } else {
        Err(NodeError::Transport("hub rejected hello".to_owned()))
    }
}

/// Wait for the Hub's hello acknowledgement with a bounded timeout.
///
/// Keeping the wait in the library makes every failure branch testable without
/// depending on the binary's `main` wiring.
pub async fn wait_for_hello_ack<S>(
    stream: &mut WebSocketStream<S>,
    timeout: Duration,
) -> Result<(), NodeError>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let ack = tokio::time::timeout(timeout, stream.next())
        .await
        .map_err(|_| NodeError::Transport("timed out waiting for hello ack".to_owned()))?;
    match ack {
        Some(Ok(Message::Text(text))) => parse_hello_ack(&text),
        Some(Ok(Message::Close(_))) | None => Err(NodeError::Transport(
            "hub closed before hello ack".to_owned(),
        )),
        Some(Ok(other)) => Err(NodeError::Transport(format!(
            "unexpected hello reply: {other}"
        ))),
        Some(Err(error)) => Err(NodeError::Transport(format!("hello reply failed: {error}"))),
    }
}

pub fn heartbeat_frame(
    key_pair: &KeyPair,
    capabilities: &[String],
    timestamp: i64,
) -> Result<String, NodeError> {
    let public_key = key_pair.public_key();
    let node_id = identity::node_id(&public_key);
    let fingerprint = identity::fingerprint(&public_key);
    let heartbeat = Heartbeat {
        node_id: node_id.clone(),
        timestamp,
        node_version: env!("CARGO_PKG_VERSION").to_owned(),
        capabilities: capabilities.to_vec(),
        load: Default::default(),
        sessions: Vec::new(),
    };
    let msg = identity::canonical_heartbeat(
        &node_id,
        &fingerprint,
        heartbeat.timestamp,
        &heartbeat.node_version,
        &heartbeat.capabilities,
        &heartbeat.load,
        &heartbeat.sessions,
    );
    let signature = identity::sign(key_pair, msg.as_bytes());
    let packet = HeartbeatPacket {
        heartbeat,
        signature: identity::signature_bytes(&signature),
        public_key: identity::public_key_bytes(&public_key),
    };
    Ok(protocol::encode(&Command::Heartbeat(packet))?)
}

/// Send a heartbeat frame every `interval` until the socket closes.
pub async fn send_heartbeat_loop(
    stream: &mut WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
    key_pair: &KeyPair,
    capabilities: &[String],
    interval: Duration,
) -> Result<(), NodeError> {
    loop {
        let frame = heartbeat_frame(key_pair, capabilities, now_millis()?)?;
        if let Err(error) = stream
            .send(Message::Text(frame.into()))
            .await
            .map_err(|error| NodeError::Transport(format!("heartbeat send failed: {error}")))
        {
            break Err(error);
        }
        tokio::time::sleep(interval).await;
    }
}

/// Current Unix time in milliseconds, with a readable error on clock failure.
fn now_millis() -> Result<i64, NodeError> {
    let elapsed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| NodeError::Transport(format!("system clock before epoch: {error}")))?;
    i64::try_from(elapsed.as_millis())
        .map_err(|error| NodeError::Transport(format!("timestamp out of range: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::StreamExt;
    use std::net::TcpListener as StdTcpListener;
    use tokio::io::{duplex, DuplexStream};
    use tokio::net::TcpListener;
    use tokio_tungstenite::{accept_async, client_async, WebSocketStream};

    #[test]
    fn parse_hello_ack_accepts_ok_true() {
        let text = protocol::encode(&protocol::HelloAck { ok: true }).expect("encode ack");
        parse_hello_ack(&text).expect("ack accepted");
    }

    #[test]
    fn parse_hello_ack_rejects_ok_false() {
        let text = protocol::encode(&protocol::HelloAck { ok: false }).expect("encode ack");
        let error = parse_hello_ack(&text).expect_err("ack rejected");
        assert_eq!(error.to_string(), "hub rejected hello");
    }

    #[test]
    fn parse_hello_ack_rejects_invalid_json() {
        let error = parse_hello_ack("not-json").expect_err("invalid ack");
        assert!(matches!(error, NodeError::Protocol(_)));
    }

    #[test]
    fn build_hello_produces_verifiable_signature() {
        let key_pair = KeyPair::generate();
        let capabilities = vec!["acp".to_owned(), "session/list".to_owned()];
        let packet = build_hello(&key_pair, capabilities.clone()).expect("build hello");
        let vk = key_pair.public_key();
        assert_eq!(packet.hello.node_id, identity::node_id(&vk));
        assert_eq!(packet.hello.fingerprint, identity::fingerprint(&vk));
        assert_eq!(packet.hello.capabilities, capabilities);
        assert_eq!(packet.public_key.len(), 32);
        assert_eq!(packet.signature.len(), 64);
        let verified = identity::verify_hello(
            &packet.public_key,
            &packet.signature,
            &packet.hello.node_id,
            &packet.hello.fingerprint,
            &packet.hello.capabilities,
        )
        .expect("verify hello");
        assert!(verified);
    }

    #[test]
    fn hub_url_validates_bind_address() {
        let url = hub_url("127.0.0.1:8080").expect("valid url");
        assert_eq!(url, "ws://127.0.0.1:8080");
        assert_eq!(hub_url("[::1]:9000").expect("ipv6 url"), "ws://[::1]:9000");
        for bad in ["not-an-address", "0.0.0.0:8080", "[::]:8080"] {
            let error = hub_url(bad).expect_err("invalid bind");
            assert!(
                error.to_string().contains("invalid hub bind")
                    || error.to_string().contains("concrete")
            );
        }
    }

    #[test]
    fn hub_url_from_uses_env_bind() {
        let url = hub_url_from(|_| Ok("127.0.0.1:9001".to_owned())).expect("env bind url");
        assert_eq!(url, "ws://127.0.0.1:9001");
        let error = hub_url_from(|_| Ok("0.0.0.0:9001".to_owned())).expect_err("invalid bind");
        assert!(error.to_string().contains("concrete"));
    }

    #[test]
    fn hub_url_from_defaults_when_env_is_absent() {
        let url = hub_url_from(|_| Err(std::env::VarError::NotPresent)).expect("default url");
        assert_eq!(url, "ws://127.0.0.1:8080");
    }

    #[test]
    fn hub_url_from_reports_non_unicode_env_value() {
        let error = hub_url_from(|_| Err(std::env::VarError::NotUnicode("\u{FFFD}".into())))
            .expect_err("invalid env value");
        assert!(error
            .to_string()
            .contains("invalid AFHUB_BIND environment value"));
    }

    #[test]
    fn heartbeat_frame_round_trips_as_signed_command() {
        let key_pair = KeyPair::generate();
        let capabilities = vec!["acp".to_owned()];
        let frame = heartbeat_frame(&key_pair, &capabilities, 1234).expect("heartbeat frame");
        let packet: HeartbeatPacket = protocol::decode(&frame).expect("decode heartbeat frame");
        assert_eq!(
            packet.heartbeat.node_id,
            identity::node_id(&key_pair.public_key())
        );
        assert_eq!(packet.heartbeat.timestamp, 1234);
        assert_eq!(packet.heartbeat.node_version, env!("CARGO_PKG_VERSION"));
        assert_eq!(packet.heartbeat.capabilities, capabilities);
        assert_eq!(packet.heartbeat.load, serde_json::Value::Null);
        assert!(packet.heartbeat.sessions.is_empty());
        assert_eq!(packet.public_key.len(), 32);
        assert_eq!(packet.signature.len(), 64);
        let verified = identity::verify_heartbeat_claim(&identity::HeartbeatClaim {
            public_key_bytes: &packet.public_key,
            signature_bytes: &packet.signature,
            claimed_node_id: &packet.heartbeat.node_id,
            claimed_fingerprint: &identity::fingerprint(&key_pair.public_key()),
            timestamp: packet.heartbeat.timestamp,
            node_version: &packet.heartbeat.node_version,
            capabilities: &packet.heartbeat.capabilities,
            load: &packet.heartbeat.load,
            sessions: &packet.heartbeat.sessions,
        })
        .expect("verify heartbeat");
        assert!(verified);
    }

    #[tokio::test]
    async fn connect_returns_error_for_closed_port() {
        let listener = StdTcpListener::bind("127.0.0.1:0").expect("bind probe");
        let port = listener.local_addr().expect("local addr").port();
        drop(listener);
        let url = format!("ws://127.0.0.1:{port}");
        let error = connect(&url).await.expect_err("connect must fail");
        assert!(error
            .to_string()
            .contains(&format!("cannot connect to {url}")));
    }

    #[tokio::test]
    async fn connect_and_heartbeat_loop_send_frames() {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind websocket listener");
        let url = format!("ws://{}", listener.local_addr().expect("local addr"));
        let key_pair = KeyPair::generate();
        let capabilities = vec!["acp".to_owned(), "session/list".to_owned()];

        let (client, server) = tokio::join!(connect(&url), async {
            let (tcp, _) = listener.accept().await.expect("accept client");
            tokio_tungstenite::accept_async(tcp)
                .await
                .expect("websocket handshake")
        });
        let mut client = client.expect("connect to live listener");
        let mut server = server;

        let loop_keys = key_pair.clone();
        let loop_caps = capabilities.clone();
        let handle = tokio::spawn(async move {
            send_heartbeat_loop(
                &mut client,
                &loop_keys,
                &loop_caps,
                Duration::from_millis(20),
            )
            .await
        });

        for _ in 0..2 {
            let frame = tokio::time::timeout(Duration::from_secs(5), server.next())
                .await
                .expect("heartbeat must arrive")
                .expect("server stream must stay open")
                .expect("websocket frame must be valid")
                .into_text()
                .expect("heartbeat frame must be text");
            let packet: HeartbeatPacket =
                protocol::decode(frame.as_str()).expect("decode heartbeat frame");
            assert_eq!(
                packet.heartbeat.node_id,
                identity::node_id(&key_pair.public_key())
            );
            assert_eq!(packet.heartbeat.capabilities, capabilities);
            assert_eq!(packet.heartbeat.node_version, env!("CARGO_PKG_VERSION"));
            assert!(packet.heartbeat.timestamp > 1_600_000_000_000);
            assert_eq!(packet.public_key.len(), 32);
            assert_eq!(packet.signature.len(), 64);
        }

        drop(server);
        let result = tokio::time::timeout(Duration::from_secs(5), handle)
            .await
            .expect("heartbeat loop must stop after the socket closes")
            .expect("heartbeat task must not panic");
        assert!(result.is_err());
    }

    async fn ack_pair() -> (WebSocketStream<DuplexStream>, WebSocketStream<DuplexStream>) {
        let (client_raw, server_raw) = duplex(4096);
        let (client_res, server_res) = tokio::join!(
            client_async("ws://localhost/", client_raw),
            accept_async(server_raw)
        );
        let (client, _) = client_res.expect("client websocket handshake");
        let server = server_res.expect("server websocket handshake");
        (client, server)
    }

    #[tokio::test]
    async fn wait_for_hello_ack_accepts_typed_ok() {
        let (mut client, mut server) = ack_pair().await;
        let text = protocol::encode(&protocol::HelloAck { ok: true }).expect("encode ack");
        server
            .send(Message::Text(text.into()))
            .await
            .expect("send ack");
        wait_for_hello_ack(&mut client, Duration::from_secs(2))
            .await
            .expect("ack accepted");
    }

    #[tokio::test]
    async fn wait_for_hello_ack_rejects_unexpected_binary() {
        let (mut client, mut server) = ack_pair().await;
        server
            .send(Message::Binary(
                tokio_tungstenite::tungstenite::Bytes::from_static(&[1, 2, 3]),
            ))
            .await
            .expect("send binary reply");
        let error = wait_for_hello_ack(&mut client, Duration::from_secs(2))
            .await
            .expect_err("binary reply rejected");
        assert!(error.to_string().starts_with("unexpected hello reply"));
    }

    #[tokio::test]
    async fn wait_for_hello_ack_rejects_ok_false() {
        let (mut client, mut server) = ack_pair().await;
        let text = protocol::encode(&protocol::HelloAck { ok: false }).expect("encode ack");
        server
            .send(Message::Text(text.into()))
            .await
            .expect("send ack");
        let error = wait_for_hello_ack(&mut client, Duration::from_secs(2))
            .await
            .expect_err("ack rejected");
        assert_eq!(error.to_string(), "hub rejected hello");
    }

    #[tokio::test]
    async fn wait_for_hello_ack_times_out() {
        let (mut client, _server) = ack_pair().await;
        let error = wait_for_hello_ack(&mut client, Duration::from_millis(20))
            .await
            .expect_err("timeout");
        assert_eq!(error.to_string(), "timed out waiting for hello ack");
    }

    #[tokio::test]
    async fn wait_for_hello_ack_rejects_closed_connection() {
        let (mut client, mut server) = ack_pair().await;
        server
            .send(Message::Close(None))
            .await
            .expect("send close frame");
        let error = wait_for_hello_ack(&mut client, Duration::from_secs(2))
            .await
            .expect_err("closed before ack");
        assert_eq!(error.to_string(), "hub closed before hello ack");
    }

    #[tokio::test]
    async fn wait_for_hello_ack_rejects_transport_error() {
        let (mut client, server) = ack_pair().await;
        drop(server);
        let error = wait_for_hello_ack(&mut client, Duration::from_secs(2))
            .await
            .expect_err("transport error");
        assert!(error.to_string().starts_with("hello reply failed"));
    }

    #[tokio::test]
    async fn handshake_helper_sends_hello_and_parses_typed_ack() {
        let key_pair = KeyPair::generate();
        let capabilities = vec!["acp".to_owned()];
        let packet = build_hello(&key_pair, capabilities.clone()).expect("build hello");
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind websocket listener");
        let url = format!("ws://{}", listener.local_addr().expect("local addr"));
        let ack_text = protocol::encode(&protocol::HelloAck { ok: true }).expect("encode ack");
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.expect("accept");
            let mut ws = accept_async(tcp).await.expect("handshake");
            let incoming = ws
                .next()
                .await
                .expect("frame")
                .expect("valid frame")
                .into_text()
                .expect("text");
            let decoded: protocol::HelloPacket = protocol::decode(&incoming).expect("hello frame");
            ws.send(Message::Text(ack_text.into()))
                .await
                .expect("send ack");
            decoded
        });
        let mut stream = connect(&url).await.expect("connect");
        let hello_frame = protocol::encode(&Command::Hello(packet.clone())).expect("encode hello");
        stream
            .send(Message::Text(hello_frame.into()))
            .await
            .expect("send hello");
        let reply = tokio::time::timeout(Duration::from_secs(5), stream.next())
            .await
            .expect("ack timeout")
            .expect("ack frame")
            .expect("valid frame")
            .into_text()
            .expect("ack text");
        parse_hello_ack(&reply).expect("ack ok");
        let received = server.await.expect("server task");
        assert_eq!(received, packet);
    }

    #[test]
    fn node_error_conversions_and_display_are_readable() {
        let error: NodeError = protocol::decode::<Command>("bad")
            .expect_err("decode fails")
            .into();
        assert!(!error.to_string().is_empty());
        let identity_error: NodeError = identity::verifying_key_from_bytes(&[0u8; 2])
            .expect_err("invalid key")
            .into();
        assert_eq!(identity_error.to_string(), "invalid Ed25519 public key");
        for error in [
            NodeError::Identity("identity".into()),
            NodeError::Address("address".into()),
            NodeError::Transport("transport".into()),
        ] {
            assert!(!error.to_string().is_empty());
        }
    }

    #[test]
    fn now_millis_returns_positive_epoch_millis() {
        let now = now_millis().expect("system clock");
        assert!(now > 1_600_000_000_000);
    }
}
