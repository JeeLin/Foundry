//! S3 read-only listing/download using SigV4 over reqwest. A purpose-built
//! signer keeps the node binary small and makes the request shape testable
//! against a local HTTP stub.

use crate::workbench::{read_response_limited, ResourceConfig};
use chrono::Utc;
use hmac::{Hmac, Mac};
use quick_xml::events::Event;
use quick_xml::Reader;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

type HmacSha256 = Hmac<Sha256>;

fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

fn hmac(key: &[u8], data: &[u8]) -> Result<Vec<u8>, String> {
    let mut mac =
        HmacSha256::new_from_slice(key).map_err(|error| format!("S3 签名密钥无效: {error}"))?;
    mac.update(data);
    Ok(mac.finalize().into_bytes().to_vec())
}

fn uri_encode(value: &str, encode_slash: bool) -> String {
    let mut output = String::new();
    for byte in value.bytes() {
        let unreserved = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
        if unreserved || (!encode_slash && byte == b'/') {
            output.push(byte as char);
        } else {
            output.push_str(&format!("%{byte:02X}"));
        }
    }
    output
}

fn endpoint(host: &str, config: &ResourceConfig) -> Result<url::Url, String> {
    let raw = if !config.endpoint.trim().is_empty() {
        config.endpoint.trim().trim_end_matches('/').to_string()
    } else if !host.trim().is_empty() {
        format!("https://{}", host.trim())
    } else {
        let region = if config.region.trim().is_empty() {
            "us-east-1"
        } else {
            config.region.trim()
        };
        format!("https://s3.{region}.amazonaws.com")
    };
    let base = if raw.contains("://") {
        raw
    } else {
        format!("https://{raw}")
    };
    url::Url::parse(&base).map_err(|error| format!("S3 endpoint 无效: {error}"))
}

fn object_url(base: &url::Url, config: &ResourceConfig, key: &str) -> Result<url::Url, String> {
    let bucket = config.bucket.trim();
    if bucket.is_empty() {
        return Err("S3 需要配置 bucket".to_string());
    }
    // Keep the user-configured endpoint path prefix; path-style works with
    // AWS and MinIO alike, so the same URL builder serves both.
    let mut url = base.clone();
    let base_path = url.path().trim_end_matches('/').to_string();
    let path = if key.is_empty() {
        format!("{base_path}/{bucket}")
    } else {
        format!("{base_path}/{bucket}/{key}")
    };
    url.set_path(&path);
    Ok(url)
}

fn signed_request(
    method: &str,
    url: &url::Url,
    region: &str,
    access_key: &str,
    secret_key: &str,
) -> Result<reqwest::RequestBuilder, String> {
    let now = Utc::now();
    let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
    let date = now.format("%Y%m%d").to_string();
    let host = url
        .host_str()
        .ok_or_else(|| "S3 endpoint 缺少主机名".to_string())?;
    let host_header = match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    };
    let canonical_uri = url.path().to_string();
    let mut pairs: Vec<(String, String)> = url
        .query_pairs()
        .map(|(key, value)| (uri_encode(&key, true), uri_encode(&value, true)))
        .collect();
    pairs.sort();
    let canonical_query = pairs
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join("&");
    let signed_headers = "host;x-amz-content-sha256;x-amz-date";
    let canonical_headers =
        format!("host:{host_header}\nx-amz-content-sha256:{EMPTY_SHA256}\nx-amz-date:{amz_date}\n");
    let canonical_request = format!(
        "{method}\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{EMPTY_SHA256}"
    );
    let scope = format!("{date}/{region}/s3/aws4_request");
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );
    let k_date = hmac(format!("AWS4{secret_key}").as_bytes(), date.as_bytes())?;
    let k_region = hmac(&k_date, region.as_bytes())?;
    let k_service = hmac(&k_region, b"s3")?;
    let k_signing = hmac(&k_service, b"aws4_request")?;
    let signature = hex::encode(hmac(&k_signing, string_to_sign.as_bytes())?);
    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={access_key}/{scope}, SignedHeaders={signed_headers}, Signature={signature}"
    );
    Ok(reqwest::Client::new()
        .request(
            reqwest::Method::from_bytes(method.as_bytes())
                .map_err(|error| format!("S3 请求方法无效: {error}"))?,
            url.clone(),
        )
        .header("x-amz-date", amz_date)
        .header("x-amz-content-sha256", EMPTY_SHA256)
        .header("authorization", authorization))
}

fn append_field(
    current: &str,
    value: &str,
    key: &mut String,
    size: &mut String,
    modified: &mut String,
    truncated: &mut bool,
    next_token: &mut String,
) {
    match current {
        "Key" => key.push_str(value),
        "Size" => size.push_str(value),
        "LastModified" => modified.push_str(value),
        "IsTruncated" => *truncated = value.eq_ignore_ascii_case("true"),
        "NextContinuationToken" => next_token.push_str(value),
        _ => {}
    }
}

fn parse_list_xml(xml: &str) -> Result<Value, String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut objects = Vec::new();
    let mut key = String::new();
    let mut size = String::new();
    let mut modified = String::new();
    let mut truncated = false;
    let mut next_token = String::new();
    let mut current = String::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(event)) => {
                current = event.name().as_ref().to_string();
            }
            Ok(Event::Text(text)) => {
                let unescaped = quick_xml::escape::unescape(text.as_ref());
                let value = unescaped.map_err(|error| error.to_string())?;
                append_field(
                    &current,
                    &value,
                    &mut key,
                    &mut size,
                    &mut modified,
                    &mut truncated,
                    &mut next_token,
                );
            }
            Ok(Event::GeneralRef(reference)) => {
                let value = if let Ok(Some(character)) = reference.resolve_char_ref() {
                    character.to_string()
                } else {
                    quick_xml::escape::resolve_predefined_entity(reference.as_ref())
                        .unwrap_or("")
                        .to_string()
                };
                append_field(
                    &current,
                    &value,
                    &mut key,
                    &mut size,
                    &mut modified,
                    &mut truncated,
                    &mut next_token,
                );
            }
            Ok(Event::End(event)) => {
                if event.name().as_ref() == "Contents" {
                    objects.push(json!({
                        "key": key,
                        "size": size.parse::<u64>().unwrap_or_default(),
                        "modified_at": modified,
                        "is_dir": false,
                    }));
                    key.clear();
                    size.clear();
                    modified.clear();
                }
                current.clear();
            }
            Ok(Event::Eof) => break,
            Err(error) => return Err(format!("S3 响应解析失败: {error}")),
            _ => {}
        }
    }
    Ok(json!({
        "objects": objects,
        "truncated": truncated,
        "next_token": next_token,
    }))
}

pub async fn list(
    host: &str,
    config: &ResourceConfig,
    access_key: &str,
    secret_key: &str,
    prefix: &str,
    token: &str,
) -> Result<Value, String> {
    let base = endpoint(host, config)?;
    let region = if config.region.trim().is_empty() {
        "us-east-1"
    } else {
        config.region.trim()
    };
    let mut url = object_url(&base, config, "")?;
    url.query_pairs_mut().append_pair("list-type", "2");
    if !prefix.trim().is_empty() {
        url.query_pairs_mut().append_pair("prefix", prefix.trim());
    }
    if !token.trim().is_empty() {
        url.query_pairs_mut()
            .append_pair("continuation-token", token.trim());
    }
    let request = signed_request("GET", &url, region, access_key, secret_key)?;
    let response = request
        .send()
        .await
        .map_err(|error| format!("S3 请求失败: {error}"))?;
    let status = response.status();
    let body = read_response_limited(response, "S3 列表").await?;
    let body = String::from_utf8(body).map_err(|_| "S3 列表响应不是有效的 UTF-8".to_string())?;
    if !status.is_success() {
        return Err(format!("S3 列表失败: {status} {body}"));
    }
    parse_list_xml(&body)
}

pub async fn download(
    host: &str,
    config: &ResourceConfig,
    access_key: &str,
    secret_key: &str,
    key: &str,
) -> Result<Vec<u8>, String> {
    let base = endpoint(host, config)?;
    let region = if config.region.trim().is_empty() {
        "us-east-1"
    } else {
        config.region.trim()
    };
    let url = object_url(&base, config, key)?;
    let request = signed_request("GET", &url, region, access_key, secret_key)?;
    let response = request
        .send()
        .await
        .map_err(|error| format!("S3 下载失败: {error}"))?;
    let status = response.status();
    if !status.is_success() {
        let body = read_response_limited(response, "S3 下载")
            .await
            .unwrap_or_default();
        let body = String::from_utf8_lossy(&body).to_string();
        return Err(format!("S3 下载失败: {status} {body}"));
    }
    read_response_limited(response, "S3 下载").await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workbench::test_support::{http_stub, HttpReply};
    use crate::workbench::MAX_TRANSFER_BYTES;

    fn config() -> ResourceConfig {
        ResourceConfig {
            bucket: "bucket".into(),
            region: "cn-north-1".into(),
            ..Default::default()
        }
    }

    #[test]
    fn uri_encoding_matches_sigv4_rules() {
        assert_eq!(uri_encode("a b/c", true), "a%20b%2Fc");
        assert_eq!(uri_encode("a b/c", false), "a%20b/c");
        assert_eq!(uri_encode("A-z_0.9~", true), "A-z_0.9~");
    }

    #[test]
    fn endpoints_resolve_from_config_host_and_region() {
        let mut settings = config();
        assert_eq!(
            endpoint("", &settings).unwrap().as_str(),
            "https://s3.cn-north-1.amazonaws.com/"
        );
        settings.region.clear();
        assert_eq!(
            endpoint("", &settings).unwrap().as_str(),
            "https://s3.us-east-1.amazonaws.com/"
        );
        settings.endpoint = "http://localhost:9000/".into();
        assert_eq!(
            endpoint("ignored", &settings).unwrap().as_str(),
            "http://localhost:9000/"
        );
        settings.endpoint = "minio.internal".into();
        assert_eq!(
            endpoint("", &settings).unwrap().as_str(),
            "https://minio.internal/"
        );
        settings.endpoint = "http://[::1".into();
        assert!(endpoint("", &settings).is_err());
        let mut host_config = config();
        host_config.endpoint.clear();
        assert_eq!(
            endpoint("s3.example:9000", &host_config).unwrap().as_str(),
            "https://s3.example:9000/"
        );
    }

    #[test]
    fn object_url_requires_a_bucket() {
        let base = url::Url::parse("http://localhost:9000").unwrap();
        let mut settings = config();
        assert_eq!(
            object_url(&base, &settings, "a/b.txt").unwrap().as_str(),
            "http://localhost:9000/bucket/a/b.txt"
        );
        let prefixed = url::Url::parse("http://localhost:9000/s3/").unwrap();
        assert_eq!(
            object_url(&prefixed, &settings, "a/b.txt")
                .unwrap()
                .as_str(),
            "http://localhost:9000/s3/bucket/a/b.txt"
        );
        settings.bucket.clear();
        assert!(object_url(&base, &settings, "a").is_err());
    }

    #[test]
    fn signed_requests_carry_authorization_and_reject_bad_inputs() {
        let url = url::Url::parse("http://localhost:9000/bucket?prefix=a b").unwrap();
        let request = signed_request("GET", &url, "us-east-1", "ak", "sk").unwrap();
        let built = request.build().unwrap();
        let auth = built
            .headers()
            .get("authorization")
            .unwrap()
            .to_str()
            .unwrap();
        assert!(auth.starts_with("AWS4-HMAC-SHA256 Credential=ak/"));
        assert!(auth.contains("SignedHeaders=host;x-amz-content-sha256;x-amz-date"));
        assert!(built.headers().get("x-amz-date").is_some());

        let with_port = url::Url::parse("http://localhost:9000/bucket").unwrap();
        assert!(signed_request("GET", &with_port, "us-east-1", "ak", "sk").is_ok());
        let without_port = url::Url::parse("http://localhost/bucket").unwrap();
        assert!(signed_request("GET", &without_port, "us-east-1", "ak", "sk").is_ok());
        assert!(signed_request("BAD METHOD", &url, "us-east-1", "ak", "sk").is_err());
        let no_host = url::Url::parse("file:///tmp/x").unwrap();
        assert!(signed_request("GET", &no_host, "us-east-1", "ak", "sk").is_err());
    }

    #[test]
    fn list_xml_handles_references_and_errors() {
        let xml = r#"<ListBucketResult><Unknown>ignored</Unknown><Contents><Key>&#65;&amp;</Key><Size>x</Size></Contents></ListBucketResult>"#;
        let value = parse_list_xml(xml).unwrap();
        assert_eq!(value["objects"][0]["key"], json!("A&"));
        assert_eq!(value["objects"][0]["size"], json!(0));
        assert!(parse_list_xml("<ListBucketResult><Key>a&b</Key></ListBucketResult>").is_err());
    }

    #[test]
    fn list_xml_parses_objects_and_truncation() {
        let xml = r#"<?xml version="1.0"?>
        <ListBucketResult>
          <IsTruncated>true</IsTruncated>
          <NextContinuationToken>next</NextContinuationToken>
          <Contents>
            <Key>a&amp;b</Key>
            <Size>12</Size>
            <LastModified>2026-01-01T00:00:00Z</LastModified>
          </Contents>
        </ListBucketResult>"#;
        let value = parse_list_xml(xml).unwrap();
        assert_eq!(value["truncated"], json!(true));
        assert_eq!(value["next_token"], json!("next"));
        assert_eq!(value["objects"][0]["key"], json!("a&b"));
        assert_eq!(value["objects"][0]["size"], json!(12));
        assert_eq!(
            value["objects"][0]["modified_at"],
            json!("2026-01-01T00:00:00Z")
        );

        let empty = parse_list_xml("<ListBucketResult/>").unwrap();
        assert_eq!(empty["objects"], json!([]));
        assert_eq!(empty["truncated"], json!(false));
        assert!(parse_list_xml("<a></b>").is_err());
    }

    #[tokio::test]
    async fn list_builds_a_prefix_request_and_returns_objects() {
        let xml = r#"<ListBucketResult><Contents><Key>k</Key><Size>1</Size></Contents></ListBucketResult>"#;
        let endpoint = http_stub(vec![HttpReply::ok(xml)]).await;
        let mut settings = config();
        settings.endpoint = endpoint;
        let value = list("ignored", &settings, "ak", "sk", "pre ", "")
            .await
            .unwrap();
        assert_eq!(value["objects"][0]["key"], json!("k"));

        let endpoint = http_stub(vec![HttpReply::status(403, "denied")]).await;
        settings.endpoint = endpoint;
        let error = list("ignored", &settings, "ak", "sk", "", "")
            .await
            .unwrap_err();
        assert!(error.contains("S3 列表失败"), "{error}");

        let endpoint = http_stub(vec![HttpReply::ok("x".repeat(MAX_TRANSFER_BYTES + 1))]).await;
        settings.endpoint = endpoint;
        let error = list("ignored", &settings, "ak", "sk", "", "")
            .await
            .unwrap_err();
        assert!(error.contains("上限"), "{error}");

        let endpoint = http_stub(vec![HttpReply::declared_length("", 10)]).await;
        settings.endpoint = endpoint;
        let error = list("ignored", &settings, "ak", "sk", "", "")
            .await
            .unwrap_err();
        assert!(error.contains("响应读取失败"), "{error}");

        let xml = r#"<ListBucketResult><Contents><Key>k</Key></Contents></ListBucketResult>"#;
        let endpoint = http_stub(vec![HttpReply::ok(xml)]).await;
        settings.endpoint = endpoint;
        settings.region.clear();
        let value = list("ignored", &settings, "ak", "sk", "", "next")
            .await
            .unwrap();
        assert_eq!(value["objects"][0]["key"], json!("k"));
    }

    #[tokio::test]
    async fn download_returns_bytes_and_enforces_limits() {
        let endpoint = http_stub(vec![HttpReply::ok("payload")]).await;
        let mut settings = config();
        settings.endpoint = endpoint;
        let bytes = download("ignored", &settings, "ak", "sk", "a.txt")
            .await
            .unwrap();
        assert_eq!(bytes, b"payload");

        let endpoint = http_stub(vec![HttpReply::status(404, "missing")]).await;
        settings.endpoint = endpoint;
        let error = download("ignored", &settings, "ak", "sk", "a.txt")
            .await
            .unwrap_err();
        assert!(error.contains("S3 下载失败"), "{error}");

        let endpoint =
            http_stub(vec![HttpReply::declared_length("", MAX_TRANSFER_BYTES + 1)]).await;
        settings.endpoint = endpoint;
        let error = download("ignored", &settings, "ak", "sk", "a.txt")
            .await
            .unwrap_err();
        assert!(error.contains("上限"), "{error}");

        let endpoint = http_stub(vec![HttpReply::ok("x".repeat(MAX_TRANSFER_BYTES + 1))]).await;
        settings.endpoint = endpoint;
        let error = download("ignored", &settings, "ak", "sk", "a.txt")
            .await
            .unwrap_err();
        assert!(error.contains("上限"), "{error}");

        let endpoint = http_stub(vec![HttpReply::declared_length("", 10)]).await;
        settings.endpoint = endpoint;
        let error = download("ignored", &settings, "ak", "sk", "a.txt")
            .await
            .unwrap_err();
        assert!(error.contains("响应读取失败"), "{error}");

        let mut chunked = HttpReply::ok("x".repeat(MAX_TRANSFER_BYTES + 1));
        chunked.content_length = None;
        chunked.omit_content_length = true;
        let endpoint = http_stub(vec![chunked]).await;
        settings.endpoint = endpoint;
        settings.region.clear();
        let error = download("ignored", &settings, "ak", "sk", "a.txt")
            .await
            .unwrap_err();
        assert!(error.contains("上限"), "{error}");
    }

    #[tokio::test]
    async fn requests_surface_transport_errors() {
        let mut settings = config();
        settings.endpoint = "http://127.0.0.1:1".into();
        assert!(list("", &settings, "ak", "sk", "", "").await.is_err());
        assert!(download("", &settings, "ak", "sk", "a").await.is_err());
    }
}
