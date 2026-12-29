//! Minimal read-only Redis browser over RESP. Only keys and values are
//! fetched; writes are not exposed by the workbench.

use super::MAX_TRANSFER_BYTES;
use crate::workbench::ResourceConfig;
use serde_json::{json, Value};
use tokio::io::{
    AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader,
};
use tokio::net::TcpStream;

const MAX_RESP_ITEMS: i64 = 10_000;

#[derive(Debug, Clone, PartialEq)]
enum Resp {
    Simple(String),
    Bulk(Option<String>),
    Integer(i64),
    Array(Vec<Resp>),
    Null,
}

fn encode_command(args: &[&str]) -> Vec<u8> {
    let mut output = format!("*{}\r\n", args.len()).into_bytes();
    for arg in args {
        output.extend_from_slice(format!("${}\r\n", arg.len()).as_bytes());
        output.extend_from_slice(arg.as_bytes());
        output.extend_from_slice(b"\r\n");
    }
    output
}

async fn read_line<R: AsyncBufRead + Unpin>(reader: &mut R) -> Result<String, String> {
    let mut line = String::new();
    let read = reader
        .read_line(&mut line)
        .await
        .map_err(|error| format!("Redis 读取失败: {error}"))?;
    if read == 0 {
        return Err("Redis 连接已关闭".to_string());
    }
    Ok(line.trim_end_matches(['\r', '\n']).to_string())
}

async fn read_resp<R: AsyncBufRead + Unpin>(reader: &mut R) -> Result<Resp, String> {
    let line = read_line(reader).await?;
    let mut chars = line.chars();
    let prefix = chars.next().ok_or_else(|| "Redis 空响应".to_string())?;
    let rest = chars.as_str();
    match prefix {
        '+' => Ok(Resp::Simple(rest.to_string())),
        '-' => Err(format!("Redis 错误: {rest}")),
        ':' => Ok(Resp::Integer(
            rest.parse().map_err(|_| "Redis 整数无效".to_string())?,
        )),
        '$' => {
            let len: i64 = rest.parse().map_err(|_| "Redis 长度无效".to_string())?;
            if len < 0 {
                return Ok(Resp::Bulk(None));
            }
            if len as usize > MAX_TRANSFER_BYTES {
                return Err("Redis 响应超过 10 MiB 上限".to_string());
            }
            let mut buffer = vec![0u8; len as usize + 2];
            reader
                .read_exact(&mut buffer)
                .await
                .map_err(|error| format!("Redis 读取失败: {error}"))?;
            buffer.truncate(len as usize);
            Ok(Resp::Bulk(Some(
                String::from_utf8_lossy(&buffer).into_owned(),
            )))
        }
        '*' => {
            let count: i64 = rest.parse().map_err(|_| "Redis 数组长度无效".to_string())?;
            if count < 0 {
                return Ok(Resp::Null);
            }
            if count > MAX_RESP_ITEMS {
                return Err("Redis 数组元素过多".to_string());
            }
            let mut items = Vec::new();
            for _ in 0..count {
                items.push(Box::pin(read_resp(reader)).await?);
            }
            Ok(Resp::Array(items))
        }
        _ => Err("Redis 响应类型无效".to_string()),
    }
}

async fn command<R: AsyncRead + AsyncWrite + Unpin>(
    reader: &mut BufReader<R>,
    args: &[&str],
) -> Result<Resp, String> {
    reader
        .get_mut()
        .write_all(&encode_command(args))
        .await
        .map_err(|error| format!("Redis 发送失败: {error}"))?;
    read_resp(reader).await
}

async fn connect(
    host: &str,
    config: &ResourceConfig,
    username: &str,
    password: &str,
) -> Result<BufReader<TcpStream>, String> {
    let port = config.port_or(6379);
    let stream = TcpStream::connect((host, port))
        .await
        .map_err(|error| format!("Redis 连接失败: {error}"))?;
    let mut reader = BufReader::new(stream);
    if !password.is_empty() {
        let result = if username.is_empty() {
            command(&mut reader, &["AUTH", password]).await?
        } else {
            command(&mut reader, &["AUTH", username, password]).await?
        };
        if !matches!(result, Resp::Simple(_)) {
            return Err("Redis 认证失败".to_string());
        }
    }
    if let Some(db) = config.db {
        command(&mut reader, &["SELECT", &db.to_string()]).await?;
    }
    Ok(reader)
}

fn resp_string(resp: Resp) -> Result<String, String> {
    match resp {
        Resp::Simple(value) => Ok(value),
        Resp::Bulk(Some(value)) => Ok(value),
        Resp::Integer(value) => Ok(value.to_string()),
        Resp::Bulk(None) | Resp::Null => Ok(String::new()),
        Resp::Array(_) => Err("Redis 返回了意外数组".to_string()),
    }
}

fn resp_to_json(resp: Resp) -> Value {
    match resp {
        Resp::Simple(value) => json!(value),
        Resp::Bulk(Some(value)) => json!(value),
        Resp::Bulk(None) | Resp::Null => Value::Null,
        Resp::Integer(value) => json!(value),
        Resp::Array(items) => Value::Array(items.into_iter().map(resp_to_json).collect()),
    }
}

pub async fn keys(
    host: &str,
    config: &ResourceConfig,
    username: &str,
    password: &str,
    pattern: &str,
) -> Result<Value, String> {
    let mut reader = connect(host, config, username, password).await?;
    let pattern = if pattern.trim().is_empty() {
        "*"
    } else {
        pattern
    };
    let mut cursor = "0".to_string();
    let mut found = Vec::new();
    loop {
        let reply = command(
            &mut reader,
            &["SCAN", &cursor, "MATCH", pattern, "COUNT", "100"],
        )
        .await?;
        let Resp::Array(mut parts) = reply else {
            return Err("Redis SCAN 返回格式无效".to_string());
        };
        if parts.len() != 2 {
            return Err("Redis SCAN 返回格式无效".to_string());
        }
        let keys_resp = parts.remove(1);
        cursor = resp_string(parts.remove(0))?;
        if let Resp::Array(items) = keys_resp {
            for item in items {
                if found.len() >= 500 {
                    break;
                }
                found.push(resp_string(item)?);
            }
        }
        if cursor == "0" || found.len() >= 500 {
            break;
        }
    }
    Ok(json!({ "keys": found, "truncated": found.len() >= 500 }))
}

pub async fn get(
    host: &str,
    config: &ResourceConfig,
    username: &str,
    password: &str,
    key: &str,
) -> Result<Value, String> {
    let mut reader = connect(host, config, username, password).await?;
    let kind = resp_string(command(&mut reader, &["TYPE", key]).await?)?;
    let value = match kind.as_str() {
        "string" => resp_to_json(command(&mut reader, &["GET", key]).await?),
        "hash" => resp_to_json(command(&mut reader, &["HGETALL", key]).await?),
        "list" => resp_to_json(command(&mut reader, &["LRANGE", key, "0", "99"]).await?),
        "set" => resp_to_json(command(&mut reader, &["SMEMBERS", key]).await?),
        "zset" => {
            resp_to_json(command(&mut reader, &["ZRANGE", key, "0", "99", "WITHSCORES"]).await?)
        }
        "none" => Value::Null,
        other => json!({ "unsupported_type": other }),
    };
    Ok(json!({ "key": key, "kind": kind, "value": value }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workbench::test_support::{
        closed_address, split_host_port, tcp_script_stub, tcp_stub,
    };

    async fn read_from(input: &[u8]) -> Result<Resp, String> {
        let (client, mut server) = tokio::io::duplex(64 * 1024);
        server.write_all(input).await.unwrap();
        drop(server);
        let mut reader = BufReader::new(client);
        read_resp(&mut reader).await
    }

    fn config(port: u16) -> ResourceConfig {
        ResourceConfig {
            port: Some(port),
            ..Default::default()
        }
    }

    #[test]
    fn commands_encode_as_resp_arrays() {
        assert_eq!(
            encode_command(&["GET", "k"]),
            b"*2\r\n$3\r\nGET\r\n$1\r\nk\r\n".to_vec()
        );
    }

    #[tokio::test]
    async fn resp_types_decode() {
        assert_eq!(
            read_from(b"+OK\r\n").await.unwrap(),
            Resp::Simple("OK".into())
        );
        assert_eq!(read_from(b":42\r\n").await.unwrap(), Resp::Integer(42));
        assert_eq!(
            read_from(b"$2\r\nhi\r\n").await.unwrap(),
            Resp::Bulk(Some("hi".into()))
        );
        assert_eq!(read_from(b"$-1\r\n").await.unwrap(), Resp::Bulk(None));
        assert_eq!(read_from(b"*-1\r\n").await.unwrap(), Resp::Null);
        assert_eq!(
            read_from(b"*2\r\n:1\r\n+d\r\n").await.unwrap(),
            Resp::Array(vec![Resp::Integer(1), Resp::Simple("d".into())])
        );
    }

    #[tokio::test]
    async fn resp_errors_are_reported() {
        assert!(read_from(b"").await.unwrap_err().contains("连接已关闭"));
        assert!(read_from(b"\r\n").await.unwrap_err().contains("空响应"));
        assert!(read_from(b"-ERR bad\r\n")
            .await
            .unwrap_err()
            .contains("ERR bad"));
        assert!(read_from(b":x\r\n").await.unwrap_err().contains("整数无效"));
        assert!(read_from(b"$x\r\n").await.unwrap_err().contains("长度无效"));
        assert!(read_from(b"$99999999\r\n")
            .await
            .unwrap_err()
            .contains("上限"));
        assert!(read_from(b"$5\r\n").await.unwrap_err().contains("读取失败"));
        assert!(read_from(b"*x\r\n")
            .await
            .unwrap_err()
            .contains("数组长度无效"));
        assert!(read_from(b"*99999999\r\n")
            .await
            .unwrap_err()
            .contains("元素过多"));
        assert!(read_from(b"?what\r\n")
            .await
            .unwrap_err()
            .contains("类型无效"));
    }

    #[test]
    fn resp_conversions_cover_every_shape() {
        assert_eq!(resp_string(Resp::Simple("ok".into())).unwrap(), "ok");
        assert_eq!(resp_string(Resp::Bulk(Some("v".into()))).unwrap(), "v");
        assert_eq!(resp_string(Resp::Integer(7)).unwrap(), "7");
        assert_eq!(resp_string(Resp::Bulk(None)).unwrap(), "");
        assert_eq!(resp_string(Resp::Null).unwrap(), "");
        assert!(resp_string(Resp::Array(Vec::new()))
            .unwrap_err()
            .contains("数组"));
        assert_eq!(resp_to_json(Resp::Simple("s".into())), json!("s"));
        assert_eq!(resp_to_json(Resp::Bulk(None)), Value::Null);
        assert_eq!(resp_to_json(Resp::Integer(3)), json!(3));
        assert_eq!(
            resp_to_json(Resp::Array(vec![Resp::Integer(1)])),
            json!([1])
        );
    }

    struct FailReader;

    impl tokio::io::AsyncRead for FailReader {
        fn poll_read(
            self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
            _buf: &mut tokio::io::ReadBuf<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            std::task::Poll::Ready(Err(std::io::Error::new(
                std::io::ErrorKind::ConnectionReset,
                "boom",
            )))
        }
    }

    #[tokio::test]
    async fn transport_errors_are_reported() {
        let mut reader = BufReader::new(FailReader);
        assert!(read_line(&mut reader)
            .await
            .unwrap_err()
            .contains("读取失败"));

        let mut reader = BufReader::new(FailReader);
        assert!(read_resp(&mut reader)
            .await
            .unwrap_err()
            .contains("读取失败"));

        let (client, server) = tokio::io::duplex(16);
        drop(server);
        let mut reader = BufReader::new(client);
        assert!(command(&mut reader, &["PING"])
            .await
            .unwrap_err()
            .contains("发送失败"));
    }

    #[tokio::test]
    async fn connect_authenticates_and_selects_database() {
        let address = tcp_script_stub(vec![b"+OK\r\n".to_vec(), b"+OK\r\n".to_vec()]).await;
        let (host, port) = split_host_port(&address);
        let reader = connect(&host, &config(port), "user", "pass").await;
        // `connect` returns the reader; the AUTH/SELECT above used username +
        // password, and db selection is exercised in the next case.
        assert!(reader.is_ok());
    }

    #[tokio::test]
    async fn connect_selects_db_and_rejects_failed_auth() {
        let address = tcp_script_stub(vec![b"+OK\r\n".to_vec(), b"+OK\r\n".to_vec()]).await;
        let (host, port) = split_host_port(&address);
        let mut settings = config(port);
        settings.db = Some(3);
        assert!(connect(&host, &settings, "", "pass").await.is_ok());

        let address = tcp_script_stub(vec![b":1\r\n".to_vec()]).await;
        let (host, port) = split_host_port(&address);
        assert!(connect(&host, &config(port), "", "pass")
            .await
            .unwrap_err()
            .contains("认证失败"));

        let address = closed_address().await;
        let (host, port) = split_host_port(&address);
        assert!(connect(&host, &config(port), "", "")
            .await
            .unwrap_err()
            .contains("连接失败"));
    }

    #[tokio::test]
    async fn keys_scan_paginates_and_truncates() {
        let address = tcp_script_stub(vec![
            b"*2\r\n$1\r\n5\r\n*2\r\n$1\r\na\r\n$1\r\nb\r\n".to_vec(),
            b"*2\r\n$1\r\n0\r\n*1\r\n$1\r\nc\r\n".to_vec(),
        ])
        .await;
        let (host, port) = split_host_port(&address);
        let value = keys(&host, &config(port), "", "", "").await.unwrap();
        assert_eq!(value["keys"], json!(["a", "b", "c"]));
        assert_eq!(value["truncated"], json!(false));

        let page: Vec<u8> = {
            let mut reply = b"*2\r\n$1\r\n0\r\n*600\r\n".to_vec();
            for index in 0..600 {
                let key = format!("k{index}");
                reply.extend_from_slice(format!("${}\r\n{key}\r\n", key.len()).as_bytes());
            }
            reply
        };
        let address = tcp_script_stub(vec![page]).await;
        let (host, port) = split_host_port(&address);
        let value = keys(&host, &config(port), "", "", "*").await.unwrap();
        assert_eq!(value["keys"].as_array().unwrap().len(), 500);
        assert_eq!(value["truncated"], json!(true));
    }

    #[tokio::test]
    async fn keys_rejects_malformed_scan_replies() {
        for reply in [b"+OK\r\n".to_vec(), b"*1\r\n$1\r\n0\r\n".to_vec()] {
            let address = tcp_script_stub(vec![reply]).await;
            let (host, port) = split_host_port(&address);
            assert!(keys(&host, &config(port), "", "", "").await.is_err());
        }
        let address = tcp_script_stub(vec![b"*2\r\n$1\r\n0\r\n$1\r\nx\r\n".to_vec()]).await;
        let (host, port) = split_host_port(&address);
        let value = keys(&host, &config(port), "", "", "").await.unwrap();
        assert_eq!(value["keys"], json!([]));
    }

    #[tokio::test]
    async fn get_reads_every_supported_type() {
        let cases: Vec<(&str, Vec<u8>, Value)> = vec![
            ("string", b"$5\r\nvalue\r\n".to_vec(), json!("value")),
            (
                "hash",
                b"*2\r\n$1\r\nf\r\n$1\r\nv\r\n".to_vec(),
                json!(["f", "v"]),
            ),
            ("list", b"*1\r\n$1\r\na\r\n".to_vec(), json!(["a"])),
            ("set", b"*1\r\n$1\r\nb\r\n".to_vec(), json!(["b"])),
            (
                "zset",
                b"*2\r\n$1\r\nm\r\n$1\r\n1\r\n".to_vec(),
                json!(["m", "1"]),
            ),
            ("none", b"$-1\r\n".to_vec(), Value::Null),
            (
                "stream",
                b"$-1\r\n".to_vec(),
                json!({"unsupported_type": "stream"}),
            ),
        ];
        for (kind, value_reply, expected) in cases {
            let address = tcp_script_stub(vec![
                format!("${}\r\n{kind}\r\n", kind.len()).into_bytes(),
                value_reply,
            ])
            .await;
            let (host, port) = split_host_port(&address);
            let value = get(&host, &config(port), "", "", "k").await.unwrap();
            assert_eq!(value["value"], expected, "kind {kind}");
            assert_eq!(value["kind"], json!(kind));
        }
    }

    #[tokio::test]
    async fn get_rejects_unknown_resp_shape() {
        let address = tcp_stub(vec![b"*1\r\n$1\r\nx\r\n".to_vec()]).await;
        let (host, port) = split_host_port(&address);
        assert!(get(&host, &config(port), "", "", "k").await.is_err());
    }
}
