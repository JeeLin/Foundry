#![cfg(any(test, feature = "test-support"))]
//! Local TCP stubs for connector tests. They speak just enough HTTP / RESP to
//! exercise the real clients without external services.

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

pub struct HttpReply {
    pub status: u16,
    pub body: Vec<u8>,
    pub content_length: Option<usize>,
    /// Omit the Content-Length header so clients read until the socket closes.
    pub omit_content_length: bool,
    /// Delay before answering. Used by concurrency tests to hold one channel
    /// busy while a faster channel completes.
    pub delay: std::time::Duration,
}

impl HttpReply {
    pub fn ok(body: impl Into<Vec<u8>>) -> Self {
        Self {
            status: 200,
            body: body.into(),
            content_length: None,
            omit_content_length: false,
            delay: std::time::Duration::ZERO,
        }
    }

    pub fn status(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            body: body.into(),
            content_length: None,
            omit_content_length: false,
            delay: std::time::Duration::ZERO,
        }
    }

    pub fn declared_length(body: impl Into<Vec<u8>>, content_length: usize) -> Self {
        Self {
            status: 200,
            body: body.into(),
            content_length: Some(content_length),
            omit_content_length: false,
            delay: std::time::Duration::ZERO,
        }
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        403 => "Forbidden",
        404 => "Not Found",
        500 => "Internal Server Error",
        _ => "Status",
    }
}

async fn read_request(socket: &mut tokio::net::TcpStream) {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let read = socket.read(&mut chunk).await.unwrap();
        buffer.extend_from_slice(&chunk[..read]);
        if buffer.windows(4).any(|window| window == b"\r\n\r\n") {
            break;
        }
    }
    let position = buffer
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .unwrap();
    let head = String::from_utf8_lossy(&buffer[..position]);
    let length = head
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            if name.eq_ignore_ascii_case("content-length") {
                value.trim().parse::<usize>().ok()
            } else {
                None
            }
        })
        .unwrap_or(0);
    while buffer.len() < position + 4 + length {
        let read = socket.read(&mut chunk).await.unwrap();
        buffer.extend_from_slice(&chunk[..read]);
    }
}

/// Serves each queued response to one HTTP request. The stub listens on an
/// ephemeral local port and returns its base URL.
pub async fn http_stub(replies: Vec<HttpReply>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        for reply in replies {
            let (mut socket, _) = listener.accept().await.unwrap();
            read_request(&mut socket).await;
            if !reply.delay.is_zero() {
                tokio::time::sleep(reply.delay).await;
            }
            let length_header = if reply.omit_content_length {
                String::new()
            } else {
                let declared = reply.content_length.unwrap_or(reply.body.len());
                format!("Content-Length: {declared}\r\n")
            };
            let head = format!(
                "HTTP/1.1 {} {}\r\n{length_header}Connection: close\r\n\r\n",
                reply.status,
                reason(reply.status)
            );
            socket.write_all(head.as_bytes()).await.unwrap();
            let _ = socket.write_all(&reply.body).await;
            let _ = socket.shutdown().await;
        }
    });
    format!("http://{address}")
}

/// Serves one raw reply per accepted connection, reading the request before
/// answering so RESP clients see their command land first.
pub async fn tcp_stub(replies: Vec<Vec<u8>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        for reply in replies {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut chunk = [0u8; 1024];
            let _ = socket.read(&mut chunk).await;
            socket.write_all(&reply).await.unwrap();
            let _ = socket.shutdown().await;
        }
    });
    address.to_string()
}

pub fn split_host_port(address: &str) -> (String, u16) {
    let (host, port) = address.rsplit_once(':').unwrap();
    (host.to_string(), port.parse().unwrap())
}

/// Returns a local address that is not listening, for connection failures.
pub async fn closed_address() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    address.to_string()
}

/// Serves a script of replies over a single connection, one reply per command.
pub async fn tcp_script_stub(replies: Vec<Vec<u8>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut chunk = [0u8; 1024];
        for reply in replies {
            let _ = socket.read(&mut chunk).await;
            socket.write_all(&reply).await.unwrap();
        }
    });
    address.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::{TcpListener, TcpStream};

    #[tokio::test]
    async fn unknown_statuses_use_a_generic_reason() {
        assert_eq!(reason(418), "Status");
    }

    #[tokio::test]
    async fn read_request_waits_for_headers_and_body() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            read_request(&mut socket).await;
        });
        let mut client = TcpStream::connect(address).await.unwrap();
        client.set_nodelay(true).unwrap();
        client.write_all(b"POST / HTTP/1.1\r\n").await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        client
            .write_all(b"Content-Length: 5\r\n\r\n")
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        client.write_all(b"hello").await.unwrap();
        client.shutdown().await.unwrap();
        server.await.unwrap();
    }
}
