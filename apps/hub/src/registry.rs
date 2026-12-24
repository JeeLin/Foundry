//! Online fetch of the ACP Registry document.
//!
//! Projection of the published document lives in `acp::parse_registry_document`
//! so Hub and node share one definition of `RegistryEntry`. This module only
//! handles transport and turns failures into readable errors; callers keep the
//! existing cache when fetching fails.

use crate::api::AppError;
use acp::RegistryEntry;

pub const REGISTRY_URL: &str =
    "https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json";

/// Fetches `url` and parses it. Any transport, status, JSON or shape error
/// becomes a readable error so the caller keeps its existing cache.
pub async fn fetch_entries(
    client: &reqwest::Client,
    url: &str,
) -> Result<Vec<RegistryEntry>, AppError> {
    let response = client
        .get(url)
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
        .map_err(|error| AppError::InvalidRequest(format!("拉取 Registry 失败：{error}")))?;
    if !response.status().is_success() {
        return Err(AppError::InvalidRequest(format!(
            "拉取 Registry 失败：HTTP {}",
            response.status().as_u16()
        )));
    }
    let body = response
        .bytes()
        .await
        .map_err(|error| AppError::InvalidRequest(format!("拉取 Registry 失败：{error}")))?;
    let body = String::from_utf8_lossy(&body);
    acp::parse_registry_document(&body).map_err(AppError::InvalidRequest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn serve(status: &'static str, body: &'static str, declared: usize) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buffer = [0u8; 1024];
            let read_bytes = socket.read(&mut buffer).await.unwrap();
            assert!(read_bytes > 0, "HTTP request should not be empty");
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {declared}\r\nConnection: close\r\n\r\n{body}"
            );
            socket.write_all(response.as_bytes()).await.unwrap();
            socket.shutdown().await.unwrap();
        });
        format!("http://{address}/registry.json")
    }

    async fn fetch(url: &str) -> Result<Vec<RegistryEntry>, String> {
        fetch_entries(&reqwest::Client::new(), url)
            .await
            .map_err(|error| error.to_string())
    }

    #[tokio::test]
    async fn fetch_projects_a_live_document_and_reports_failures() {
        let document = r#"{"agents":[{"id":"opencode","name":"OpenCode","version":"2.0","distribution":{"binary":{}}}]}"#;
        let url = serve("200 OK", document, document.len()).await;
        let entries = fetch(&url).await.unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, "opencode");
        assert_eq!(entries[0].distribution, "binary");

        let broken = serve("200 OK", "not-json", 8).await;
        let error = fetch(&broken).await.unwrap_err();
        assert!(error.contains("解析") || error.contains("格式"));

        let down = serve("503 Service Unavailable", "down", 4).await;
        let error = fetch(&down).await.unwrap_err();
        assert!(error.contains("HTTP 503"));

        let truncated = serve("200 OK", "{", 100).await;
        let error = fetch(&truncated).await.unwrap_err();
        assert!(error.contains("拉取 Registry"));

        let error = fetch("http://127.0.0.1:1/registry.json").await.unwrap_err();
        assert!(error.contains("拉取 Registry"));
    }
}
