//! Global Git platform objects (GitHub / GitLab instances with encrypted
//! tokens) and the small REST client used to create, inspect and merge PR/MR.

use crate::api::{bad, AppError, OkResponse};
use crate::crypto::{credential_hint, CredentialCipher};
use crate::history::record_audit;
use crate::status::OUTCOME_OK;
use axum::extract::{Path, State};
use axum::Json;
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use std::time::Duration;

const PLATFORM_NOT_FOUND: &str = "Git 平台不存在";

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct GitPlatform {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub base_url: String,
    pub clone_protocol: String,
    pub credential_hint: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct GitPlatformRequest {
    pub name: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub credential: Option<String>,
    #[serde(default)]
    pub clone_protocol: String,
}

/// Internal record carrying the encrypted credential. Deliberately does not
/// implement `Serialize` so it can never leak to a response by accident.
#[derive(Clone, Debug)]
pub(crate) struct GitPlatformRecord {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub base_url: String,
    pub clone_protocol: String,
    pub credential_enc: String,
    pub credential_hint: String,
}

#[derive(Clone)]
pub struct GitPlatformStore {
    pool: SqlitePool,
    cipher: CredentialCipher,
}

pub(crate) fn normalize_base_url(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim().trim_end_matches('/');
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return Err(bad("base_url 必须以 http:// 或 https:// 开头"));
    }
    Ok(trimmed.to_string())
}

pub(crate) fn validate_kind(raw: &str) -> Result<&str, AppError> {
    match raw.trim() {
        "github" => Ok("github"),
        "gitlab" => Ok("gitlab"),
        _ => Err(bad("Git 平台类型只能是 github 或 gitlab")),
    }
}

pub(crate) fn validate_protocol(raw: &str) -> Result<&str, AppError> {
    match raw.trim() {
        "" | "https" => Ok("https"),
        "ssh" => Ok("ssh"),
        _ => Err(bad("clone_protocol 只能是 https 或 ssh")),
    }
}

fn platform_from_row(row: &sqlx::sqlite::SqliteRow) -> GitPlatform {
    GitPlatform {
        id: row.get(0),
        name: row.get(1),
        kind: row.get(2),
        base_url: row.get(3),
        clone_protocol: row.get(4),
        credential_hint: row.get(5),
    }
}

fn record_from_row(row: &sqlx::sqlite::SqliteRow) -> GitPlatformRecord {
    GitPlatformRecord {
        id: row.get(0),
        name: row.get(1),
        kind: row.get(2),
        base_url: row.get(3),
        clone_protocol: row.get(4),
        credential_enc: row.get(5),
        credential_hint: row.get(6),
    }
}

impl GitPlatformStore {
    pub fn new(pool: SqlitePool, cipher: CredentialCipher) -> Self {
        Self { pool, cipher }
    }

    pub(crate) async fn list(&self) -> Result<Vec<GitPlatform>, AppError> {
        list_git_platforms(&self.pool).await
    }

    async fn get(&self, id: &str) -> Result<GitPlatformRecord, AppError> {
        get_git_platform_record(&self.pool, id).await
    }

    pub(crate) async fn create(
        &self,
        request: GitPlatformRequest,
    ) -> Result<GitPlatform, AppError> {
        let name = request.name.trim();
        if name.is_empty() {
            return Err(bad("Git 平台名称不能为空"));
        }
        if name.len() > 128 || name.contains(char::is_control) {
            return Err(bad("名称过长或包含控制字符"));
        }
        let kind = validate_kind(&request.kind)?;
        let base_url = normalize_base_url(&request.base_url)?;
        let protocol = validate_protocol(&request.clone_protocol)?;
        let token = request
            .credential
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| bad("Token 不能为空"))?;
        let existing: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM git_platforms WHERE name = ?1")
                .bind(name)
                .fetch_optional(&self.pool)
                .await?;
        if existing.is_some() {
            return Err(bad(format!("Git 平台 {name} 已存在")));
        }
        let id = crate::auth::random_token();
        let encrypted = self.cipher.encrypt(token)?;
        let hint = credential_hint(token);
        let now = crate::auth::unix_seconds();
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO git_platforms (id, name, kind, base_url, credential_enc, credential_hint, clone_protocol, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
        )
        .bind(&id)
        .bind(name)
        .bind(kind)
        .bind(&base_url)
        .bind(&encrypted)
        .bind(&hint)
        .bind(protocol)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        record_audit(
            &mut tx,
            name,
            "git_platform.create",
            "页面",
            OUTCOME_OK,
            &format!("{} · {}", kind, base_url),
        )
        .await?;
        tx.commit().await?;
        self.get(&id).await.map(|record| GitPlatform {
            id: record.id,
            name: record.name,
            kind: record.kind,
            base_url: record.base_url,
            clone_protocol: record.clone_protocol,
            credential_hint: record.credential_hint,
        })
    }

    pub(crate) async fn update(
        &self,
        id: &str,
        request: GitPlatformRequest,
    ) -> Result<GitPlatform, AppError> {
        let current = self.get(id).await?;
        let name = request.name.trim();
        if name.is_empty() {
            return Err(bad("Git 平台名称不能为空"));
        }
        if name.len() > 128 || name.contains(char::is_control) {
            return Err(bad("名称过长或包含控制字符"));
        }
        let kind = validate_kind(&request.kind)?;
        let base_url = normalize_base_url(&request.base_url)?;
        let protocol = validate_protocol(&request.clone_protocol)?;
        let conflict: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM git_platforms WHERE name = ?1 AND id <> ?2")
                .bind(name)
                .bind(id)
                .fetch_optional(&self.pool)
                .await?;
        if conflict.is_some() {
            return Err(bad(format!("Git 平台 {name} 已存在")));
        }
        let now = crate::auth::unix_seconds();
        let mut tx = self.pool.begin().await?;
        match request
            .credential
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            Some(token) => {
                let encrypted = self.cipher.encrypt(token)?;
                let hint = credential_hint(token);
                sqlx::query(
                    "UPDATE git_platforms SET name = ?2, kind = ?3, base_url = ?4, credential_enc = ?5, credential_hint = ?6, clone_protocol = ?7, updated_at = ?8 WHERE id = ?1",
                )
                .bind(id)
                .bind(name)
                .bind(kind)
                .bind(&base_url)
                .bind(encrypted)
                .bind(&hint)
                .bind(protocol)
                .bind(now)
                .execute(&mut *tx)
                .await?;
            }
            None => {
                sqlx::query(
                    "UPDATE git_platforms SET name = ?2, kind = ?3, base_url = ?4, clone_protocol = ?5, updated_at = ?6 WHERE id = ?1",
                )
                .bind(id)
                .bind(name)
                .bind(kind)
                .bind(&base_url)
                .bind(protocol)
                .bind(now)
                .execute(&mut *tx)
                .await?;
            }
        }
        record_audit(
            &mut tx,
            &current.name,
            "git_platform.update",
            "页面",
            OUTCOME_OK,
            &format!("{} · {}", base_url, protocol),
        )
        .await?;
        tx.commit().await?;
        self.get(id).await.map(|record| GitPlatform {
            id: record.id,
            name: record.name,
            kind: record.kind,
            base_url: record.base_url,
            clone_protocol: record.clone_protocol,
            credential_hint: record.credential_hint,
        })
    }

    pub(crate) async fn delete(&self, id: &str) -> Result<(), AppError> {
        let current = self.get(id).await?;
        let used_by: Option<String> =
            sqlx::query_scalar("SELECT name FROM projects WHERE git_platform_id = ?1 LIMIT 1")
                .bind(id)
                .fetch_optional(&self.pool)
                .await?;
        if let Some(project) = used_by {
            return Err(bad(format!("Git 平台正被项目 {project} 使用")));
        }
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM git_platforms WHERE id = ?1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        record_audit(
            &mut tx,
            &current.name,
            "git_platform.delete",
            "页面",
            OUTCOME_OK,
            &format!("{} · {}", current.kind, current.clone_protocol),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }
}

pub(crate) async fn list_git_platforms(pool: &SqlitePool) -> Result<Vec<GitPlatform>, AppError> {
    let rows = sqlx::query(
        "SELECT id, name, kind, base_url, clone_protocol, credential_hint FROM git_platforms ORDER BY name",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows.iter().map(platform_from_row).collect())
}

pub(crate) async fn get_git_platform_record(
    pool: &SqlitePool,
    id: &str,
) -> Result<GitPlatformRecord, AppError> {
    let row = sqlx::query(
        "SELECT id, name, kind, base_url, clone_protocol, credential_enc, credential_hint FROM git_platforms WHERE id = ?1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;
    row.as_ref()
        .map(record_from_row)
        .ok_or_else(|| bad(PLATFORM_NOT_FOUND))
}

pub(crate) fn decrypt_git_token(
    cipher: Option<&CredentialCipher>,
    record: &GitPlatformRecord,
) -> Result<String, AppError> {
    if record.credential_enc.is_empty() {
        return Ok(String::new());
    }
    let Some(cipher) = cipher else {
        return Err(AppError::Internal(
            "credential cipher is not configured".to_string(),
        ));
    };
    cipher.decrypt(&record.credential_enc)
}

pub(crate) fn clone_url(platform: &GitPlatform, repo: &str) -> Result<String, AppError> {
    let repo = repo.trim().trim_matches('/');
    if repo.is_empty() {
        return Err(bad("仓库不能为空"));
    }
    let repo = repo.strip_suffix(".git").unwrap_or(repo);
    if platform.clone_protocol == "ssh" {
        let host = platform
            .base_url
            .split("://")
            .nth(1)
            .unwrap_or("")
            .split('/')
            .next()
            .unwrap_or("");
        if host.is_empty() {
            return Err(bad(format!("无法从 {} 解析主机名", platform.base_url)));
        }
        return Ok(format!("git@{host}:{repo}.git"));
    }
    Ok(format!(
        "{}/{repo}.git",
        platform.base_url.trim_end_matches('/')
    ))
}

fn api_base(platform: &GitPlatform) -> String {
    if platform.kind == "github" {
        let host = platform
            .base_url
            .split("://")
            .nth(1)
            .unwrap_or("")
            .split('/')
            .next()
            .unwrap_or("");
        if host == "github.com" {
            return "https://api.github.com".to_string();
        }
        return format!("{}/api/v3", platform.base_url.trim_end_matches('/'));
    }
    format!("{}/api/v4", platform.base_url.trim_end_matches('/'))
}

fn repo_path(kind: &str, repo: &str) -> String {
    let repo = repo.trim().trim_matches('/');
    if kind == "gitlab" {
        repo.replace('/', "%2F")
    } else {
        repo.to_string()
    }
}

pub(crate) fn sanitize(body: &str, token: &str) -> String {
    let cleaned = if token.is_empty() {
        body.to_string()
    } else {
        body.replace(token, "***")
    };
    cleaned.chars().take(500).collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PullRequestInfo {
    pub url: String,
    pub number: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PullState {
    pub merged: bool,
    pub closed_unmerged: bool,
    pub url: String,
}

/// One open issue projected from a Git platform. GitHub and GitLab responses
/// are normalized into this single shape so the rest of the Hub stays
/// platform-agnostic.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct GitIssue {
    pub number: u64,
    pub title: String,
    pub body: String,
    pub state: String,
    pub labels: Vec<String>,
    pub url: String,
}

fn json_u64(value: &serde_json::Value, key: &str) -> Result<u64, AppError> {
    value
        .get(key)
        .and_then(|item| item.as_u64())
        .ok_or_else(|| AppError::Internal(format!("Git 平台响应缺少 {key}")))
}

fn json_str(value: &serde_json::Value, key: &str) -> Result<String, AppError> {
    value
        .get(key)
        .and_then(|item| item.as_str())
        .map(str::to_string)
        .ok_or_else(|| AppError::Internal(format!("Git 平台响应缺少 {key}")))
}

fn json_text(value: &serde_json::Value, key: &str) -> String {
    value
        .get(key)
        .and_then(|item| item.as_str())
        .unwrap_or("")
        .to_string()
}

fn issue_labels(value: &serde_json::Value) -> Vec<String> {
    value
        .get("labels")
        .and_then(|item| item.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| match item {
                    serde_json::Value::String(name) => Some(name.clone()),
                    other => other
                        .get("name")
                        .and_then(|name| name.as_str())
                        .map(str::to_string),
                })
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Clone)]
pub(crate) struct GitApiClient {
    client: reqwest::Client,
}

impl GitApiClient {
    pub(crate) fn new() -> Self {
        Self {
            client: reqwest::Client::new(),
        }
    }

    fn request(
        &self,
        method: reqwest::Method,
        platform: &GitPlatform,
        token: &str,
        path: &str,
    ) -> reqwest::RequestBuilder {
        let url = format!("{}{path}", api_base(platform));
        let builder = self
            .client
            .request(method, url)
            .timeout(Duration::from_secs(15));
        if platform.kind == "gitlab" {
            builder.header("PRIVATE-TOKEN", token)
        } else {
            builder
                .header("Authorization", format!("Bearer {token}"))
                .header("Accept", "application/vnd.github+json")
                .header("User-Agent", "foundry-hub")
        }
    }

    pub(crate) async fn list_issues(
        &self,
        platform: &GitPlatform,
        token: &str,
        repo: &str,
    ) -> Result<Vec<GitIssue>, AppError> {
        let encoded = repo_path(&platform.kind, repo);
        let path = if platform.kind == "gitlab" {
            format!("/projects/{encoded}/issues?state=opened&per_page=50")
        } else {
            format!("/repos/{encoded}/issues?state=open&per_page=50")
        };
        let response = self
            .request(reqwest::Method::GET, platform, token, &path)
            .send()
            .await
            .map_err(|error| {
                AppError::InvalidRequest(format!(
                    "拉取 issue 失败：{}",
                    sanitize(&error.to_string(), token)
                ))
            })?;
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(AppError::InvalidRequest(format!(
                "拉取 issue 失败 ({status}): {}",
                sanitize(&text, token)
            )));
        }
        let value: serde_json::Value = serde_json::from_str(&text)
            .map_err(|_| AppError::Internal("Git 平台响应不是合法 JSON".to_string()))?;
        let items = value
            .as_array()
            .ok_or_else(|| AppError::Internal("Git 平台 issue 响应不是数组".to_string()))?;
        let mut issues = Vec::new();
        for item in items {
            if platform.kind == "github" && item.get("pull_request").is_some() {
                continue;
            }
            let number_key = if platform.kind == "gitlab" {
                "iid"
            } else {
                "number"
            };
            let url_key = if platform.kind == "gitlab" {
                "web_url"
            } else {
                "html_url"
            };
            let state = if platform.kind == "gitlab" {
                let raw = json_text(item, "state");
                if raw == "opened" {
                    "open".to_string()
                } else {
                    raw
                }
            } else {
                json_text(item, "state")
            };
            issues.push(GitIssue {
                number: json_u64(item, number_key)?,
                title: json_str(item, "title")?,
                body: json_text(
                    item,
                    if platform.kind == "gitlab" {
                        "description"
                    } else {
                        "body"
                    },
                ),
                state,
                labels: issue_labels(item),
                url: json_str(item, url_key)?,
            });
        }
        Ok(issues)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn create_pull_request(
        &self,
        platform: &GitPlatform,
        token: &str,
        repo: &str,
        source_branch: &str,
        target_branch: &str,
        title: &str,
        body: &str,
    ) -> Result<PullRequestInfo, AppError> {
        let encoded = repo_path(&platform.kind, repo);
        let (path, payload) = if platform.kind == "gitlab" {
            (
                format!("/projects/{encoded}/merge_requests"),
                serde_json::json!({
                    "title": title,
                    "source_branch": source_branch,
                    "target_branch": target_branch,
                    "description": body,
                }),
            )
        } else {
            (
                format!("/repos/{encoded}/pulls"),
                serde_json::json!({
                    "title": title,
                    "head": source_branch,
                    "base": target_branch,
                    "body": body,
                }),
            )
        };
        let response = self
            .request(reqwest::Method::POST, platform, token, &path)
            .json(&payload)
            .send()
            .await
            .map_err(|error| {
                AppError::InvalidRequest(format!(
                    "调用 Git 平台失败：{}",
                    sanitize(&error.to_string(), token)
                ))
            })?;
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(AppError::InvalidRequest(format!(
                "创建 PR 失败 ({status}): {}",
                sanitize(&text, token)
            )));
        }
        let value: serde_json::Value = serde_json::from_str(&text)
            .map_err(|_| AppError::Internal("Git 平台响应不是合法 JSON".to_string()))?;
        if platform.kind == "gitlab" {
            Ok(PullRequestInfo {
                url: json_str(&value, "web_url")?,
                number: json_u64(&value, "iid")?,
            })
        } else {
            Ok(PullRequestInfo {
                url: json_str(&value, "html_url")?,
                number: json_u64(&value, "number")?,
            })
        }
    }

    pub(crate) async fn pull_request_merged(
        &self,
        platform: &GitPlatform,
        token: &str,
        repo: &str,
        number: u64,
    ) -> Result<PullState, AppError> {
        let encoded = repo_path(&platform.kind, repo);
        let (path, url_key) = if platform.kind == "gitlab" {
            (
                format!("/projects/{encoded}/merge_requests/{number}"),
                "web_url",
            )
        } else {
            (format!("/repos/{encoded}/pulls/{number}"), "html_url")
        };
        let response = self
            .request(reqwest::Method::GET, platform, token, &path)
            .send()
            .await
            .map_err(|error| {
                AppError::InvalidRequest(format!(
                    "调用 Git 平台失败：{}",
                    sanitize(&error.to_string(), token)
                ))
            })?;
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(AppError::InvalidRequest(format!(
                "查询 PR 状态失败 ({status}): {}",
                sanitize(&text, token)
            )));
        }
        let value: serde_json::Value = serde_json::from_str(&text)
            .map_err(|_| AppError::Internal("Git 平台响应不是合法 JSON".to_string()))?;
        let url = value
            .get(url_key)
            .and_then(|item| item.as_str())
            .unwrap_or("")
            .to_string();
        if platform.kind == "gitlab" {
            let state = value
                .get("state")
                .and_then(|item| item.as_str())
                .unwrap_or("");
            Ok(PullState {
                merged: state == "merged",
                closed_unmerged: state == "closed",
                url,
            })
        } else {
            let merged = value
                .get("merged")
                .and_then(|item| item.as_bool())
                .unwrap_or(false)
                || value
                    .get("merged_at")
                    .and_then(|item| item.as_str())
                    .is_some();
            let state = value
                .get("state")
                .and_then(|item| item.as_str())
                .unwrap_or("");
            Ok(PullState {
                merged,
                closed_unmerged: !merged && state == "closed",
                url,
            })
        }
    }

    pub(crate) async fn merge_pull_request(
        &self,
        platform: &GitPlatform,
        token: &str,
        repo: &str,
        number: u64,
    ) -> Result<(), AppError> {
        let encoded = repo_path(&platform.kind, repo);
        let (path, payload) = if platform.kind == "gitlab" {
            (
                format!("/projects/{encoded}/merge_requests/{number}/merge"),
                serde_json::json!({}),
            )
        } else {
            (
                format!("/repos/{encoded}/pulls/{number}/merge"),
                serde_json::json!({ "merge_method": "merge" }),
            )
        };
        let response = self
            .request(reqwest::Method::PUT, platform, token, &path)
            .json(&payload)
            .send()
            .await
            .map_err(|error| {
                AppError::InvalidRequest(format!(
                    "调用 Git 平台失败：{}",
                    sanitize(&error.to_string(), token)
                ))
            })?;
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(AppError::InvalidRequest(format!(
                "合并 PR 失败 ({status}): {}",
                sanitize(&text, token)
            )));
        }
        Ok(())
    }
}

pub async fn list_git_platforms_handler(
    State(store): State<GitPlatformStore>,
) -> Result<Json<Vec<GitPlatform>>, AppError> {
    Ok(Json(store.list().await?))
}

pub async fn create_git_platform_handler(
    State(store): State<GitPlatformStore>,
    Json(request): Json<GitPlatformRequest>,
) -> Result<Json<GitPlatform>, AppError> {
    Ok(Json(store.create(request).await?))
}

pub async fn update_git_platform_handler(
    State(store): State<GitPlatformStore>,
    Path(id): Path<String>,
    Json(request): Json<GitPlatformRequest>,
) -> Result<Json<GitPlatform>, AppError> {
    Ok(Json(store.update(&id, request).await?))
}

pub async fn delete_git_platform_handler(
    State(store): State<GitPlatformStore>,
    Path(id): Path<String>,
) -> Result<Json<OkResponse>, AppError> {
    store.delete(&id).await?;
    Ok(Json(OkResponse { ok: true }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;
    use std::thread;

    async fn store() -> GitPlatformStore {
        let cipher = CredentialCipher::new(&[5u8; 32]).unwrap();
        GitPlatformStore {
            pool: crate::db::open_in_memory().await.unwrap(),
            cipher,
        }
    }

    fn request(name: &str, kind: &str, base: &str, token: Option<&str>) -> GitPlatformRequest {
        GitPlatformRequest {
            name: name.to_string(),
            kind: kind.to_string(),
            base_url: base.to_string(),
            credential: token.map(str::to_string),
            clone_protocol: String::new(),
        }
    }

    fn platform(kind: &str, base: &str, protocol: &str) -> GitPlatform {
        GitPlatform {
            id: "p".to_string(),
            name: "p".to_string(),
            kind: kind.to_string(),
            base_url: base.to_string(),
            clone_protocol: protocol.to_string(),
            credential_hint: String::new(),
        }
    }

    fn unreachable_base() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        format!("http://{addr}")
    }

    fn serve_once(status: &str, body: &str) -> (String, mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = mpsc::channel();
        let status = status.to_string();
        let body = body.to_string();
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0u8; 8192];
            let read = stream.read(&mut buffer).unwrap_or(0);
            let text = String::from_utf8_lossy(&buffer[..read]).to_string();
            let _ = tx.send(text);
            let response = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
        });
        (format!("http://{addr}"), rx)
    }

    #[tokio::test]
    async fn crud_validates_inputs_and_never_returns_the_token() {
        let store = store().await;
        let created = store
            .create(request(
                "GitHub",
                "github",
                "https://github.com/",
                Some("ghp_secret_token"),
            ))
            .await
            .unwrap();
        assert_eq!(created.base_url, "https://github.com");
        assert_eq!(created.clone_protocol, "https");
        assert_eq!(created.credential_hint, "ghp… 已保存");
        let json = serde_json::to_string(&created).unwrap();
        assert!(!json.contains("ghp_secret_token"));
        assert_eq!(store.list().await.unwrap().len(), 1);

        assert!(store
            .create(request("GitHub", "github", "https://github.com", Some("x")))
            .await
            .unwrap_err()
            .to_string()
            .contains("已存在"));
        assert!(store
            .create(request("", "github", "https://github.com", Some("x")))
            .await
            .is_err());
        assert!(store
            .create(request(
                &"x".repeat(129),
                "github",
                "https://github.com",
                Some("x")
            ))
            .await
            .is_err());
        assert!(store
            .create(request(
                "bad\u{7}name",
                "github",
                "https://github.com",
                Some("x")
            ))
            .await
            .is_err());
        assert!(store
            .create(request("x", "bitbucket", "https://github.com", Some("x")))
            .await
            .is_err());
        assert!(store
            .create(request("x", "github", "ftp://github.com", Some("x")))
            .await
            .is_err());
        assert!(store
            .create(request("x", "github", "https://", Some("x")))
            .await
            .is_err());
        assert!(store
            .create(request("x", "github", "https://github.com", None))
            .await
            .is_err());

        let mut update = request("GitLab", "gitlab", "https://gitlab.example.com", None);
        update.clone_protocol = "ssh".to_string();
        let updated = store.update(&created.id, update).await.unwrap();
        assert_eq!(updated.kind, "gitlab");
        assert_eq!(updated.clone_protocol, "ssh");
        assert_eq!(updated.credential_hint, "ghp… 已保存");

        let mut update_token =
            request("GitHub", "github", "https://github.com", Some("new_secret"));
        update_token.credential = Some("new_secret".to_string());
        let updated = store.update(&created.id, update_token).await.unwrap();
        assert!(!serde_json::to_string(&updated)
            .unwrap()
            .contains("new_secret"));
        assert_eq!(updated.credential_hint, "new… 已保存");

        sqlx::query("INSERT INTO projects (id, name, environments, git_platform_id, created_at, updated_at) VALUES ('pr', 'P', '[\"work\"]', ?1, 1, 1)")
            .bind(&created.id)
            .execute(&store.pool)
            .await
            .unwrap();
        assert!(store
            .delete(&created.id)
            .await
            .unwrap_err()
            .to_string()
            .contains("Git 平台正被项目 P 使用"));
        sqlx::query("UPDATE projects SET archived = 1")
            .execute(&store.pool)
            .await
            .unwrap();
        assert!(store
            .delete(&created.id)
            .await
            .unwrap_err()
            .to_string()
            .contains("Git 平台正被项目 P 使用"));
        sqlx::query("UPDATE projects SET git_platform_id = ''")
            .execute(&store.pool)
            .await
            .unwrap();
        store.delete(&created.id).await.unwrap();
        assert!(store.delete(&created.id).await.is_err());
    }

    #[tokio::test]
    async fn update_rejects_bad_values_and_conflicting_names() {
        let store = store().await;
        let first = store
            .create(request(
                "A",
                "github",
                "https://github.com",
                Some("token-a"),
            ))
            .await
            .unwrap();
        store
            .create(request(
                "B",
                "gitlab",
                "https://gitlab.com",
                Some("token-b"),
            ))
            .await
            .unwrap();
        assert!(store
            .update(
                &first.id,
                request("B", "github", "https://github.com", None)
            )
            .await
            .unwrap_err()
            .to_string()
            .contains("已存在"));
        assert!(store
            .update(&first.id, request("", "github", "https://github.com", None))
            .await
            .is_err());
        assert!(store
            .update(
                &first.id,
                request(&"x".repeat(129), "github", "https://github.com", None)
            )
            .await
            .is_err());
        let mut bad_protocol = request("A", "github", "https://github.com", None);
        bad_protocol.clone_protocol = "file".to_string();
        assert!(store.update(&first.id, bad_protocol).await.is_err());
    }

    #[tokio::test]
    async fn clone_url_and_api_base_cover_github_gitlab_and_self_hosted() {
        let https = platform("github", "https://github.com", "https");
        assert_eq!(
            clone_url(&https, "acme/foundry").unwrap(),
            "https://github.com/acme/foundry.git"
        );
        assert_eq!(
            clone_url(&https, "/acme/foundry.git/").unwrap(),
            "https://github.com/acme/foundry.git"
        );
        assert!(clone_url(&https, " ").is_err());
        let ssh = platform("gitlab", "https://gitlab.example.com/group", "ssh");
        assert_eq!(
            clone_url(&ssh, "group/app").unwrap(),
            "git@gitlab.example.com:group/app.git"
        );
        let broken = platform("github", "not-a-url", "ssh");
        assert!(clone_url(&broken, "a/b").is_err());
        assert_eq!(api_base(&https), "https://api.github.com");
        let enterprise = platform("github", "https://github.example.com", "https");
        assert_eq!(api_base(&enterprise), "https://github.example.com/api/v3");
        let gitlab = platform("gitlab", "https://gitlab.example.com", "https");
        assert_eq!(api_base(&gitlab), "https://gitlab.example.com/api/v4");
        assert_eq!(repo_path("gitlab", "group/app"), "group%2Fapp");
        assert_eq!(repo_path("github", "acme/foundry"), "acme/foundry");
        assert_eq!(sanitize("token secret", "secret"), "token ***");
        assert_eq!(sanitize("plain", ""), "plain");
    }

    #[tokio::test]
    async fn github_client_creates_inspects_and_merges_pull_requests() {
        let client = GitApiClient::new();
        let platform = platform("github", "https://github.com", "https");
        let (base, rx) = serve_once(
            "200 OK",
            r#"{"html_url":"https://github.com/acme/foundry/pull/7","number":7}"#,
        );
        let mut p = platform.clone();
        p.base_url = base;
        let info = client
            .create_pull_request(&p, "tok123", "acme/foundry", "fd/a", "main", "T", "B")
            .await
            .unwrap();
        assert_eq!(info.url, "https://github.com/acme/foundry/pull/7");
        assert_eq!(info.number, 7);
        let request = rx.recv().unwrap();
        assert!(request.contains("POST /api/v3/repos/acme/foundry/pulls"));
        assert!(request.contains("Bearer tok123"));

        let (base, _rx) = serve_once(
            "200 OK",
            r#"{"state":"closed","merged":false,"html_url":"u"}"#,
        );
        p.base_url = base;
        let state = client
            .pull_request_merged(&p, "tok123", "acme/foundry", 7)
            .await
            .unwrap();
        assert!(!state.merged && state.closed_unmerged);
        assert_eq!(state.url, "u");

        let (base, _rx) = serve_once(
            "200 OK",
            r#"{"state":"closed","merged":true,"html_url":"u"}"#,
        );
        p.base_url = base;
        let state = client
            .pull_request_merged(&p, "tok123", "acme/foundry", 7)
            .await
            .unwrap();
        assert!(state.merged && !state.closed_unmerged);

        let (base, _rx) = serve_once(
            "200 OK",
            r#"{"html_url":"u","merged_at":"2026-01-01T00:00:00Z"}"#,
        );
        p.base_url = base;
        let state = client
            .pull_request_merged(&p, "tok123", "acme/foundry", 7)
            .await
            .unwrap();
        assert!(state.merged);

        let (base, _rx) = serve_once("200 OK", "{}");
        p.base_url = base;
        client
            .merge_pull_request(&p, "tok123", "acme/foundry", 7)
            .await
            .unwrap();

        let (base, _rx) = serve_once("409 Conflict", r#"{"message":"bad tok123"}"#);
        p.base_url = base;
        let error = client
            .merge_pull_request(&p, "tok123", "acme/foundry", 7)
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("合并 PR 失败"));
        assert!(error.contains("***"));
        assert!(!error.contains("tok123"));
    }

    #[tokio::test]
    async fn gitlab_client_and_error_paths_are_covered() {
        let client = GitApiClient::new();
        let mut p = platform("gitlab", "https://gitlab.example.com", "https");
        let (base, rx) = serve_once(
            "200 OK",
            r#"{"web_url":"https://gitlab.example.com/mr/3","iid":3}"#,
        );
        p.base_url = base;
        let info = client
            .create_pull_request(&p, "gl-token", "group/app", "fd/a", "main", "T", "B")
            .await
            .unwrap();
        assert_eq!(info.number, 3);
        let request = rx.recv().unwrap();
        assert!(request.contains("POST /api/v4/projects/group%2Fapp/merge_requests"));
        assert!(request.to_lowercase().contains("private-token: gl-token"));

        let (base, _rx) = serve_once("200 OK", r#"{"state":"merged","web_url":"u"}"#);
        p.base_url = base;
        let state = client
            .pull_request_merged(&p, "gl-token", "group/app", 3)
            .await
            .unwrap();
        assert!(state.merged && !state.closed_unmerged);

        let (base, _rx) = serve_once("200 OK", r#"{"state":"closed","web_url":"u"}"#);
        p.base_url = base;
        let state = client
            .pull_request_merged(&p, "gl-token", "group/app", 3)
            .await
            .unwrap();
        assert!(!state.merged && state.closed_unmerged);

        let (base, _rx) = serve_once("200 OK", r#"{"state":"opened"}"#);
        p.base_url = base;
        let state = client
            .pull_request_merged(&p, "gl-token", "group/app", 3)
            .await
            .unwrap();
        assert_eq!(state.url, "");

        let (base, _rx) = serve_once("200 OK", "{}");
        p.base_url = base;
        client
            .merge_pull_request(&p, "gl-token", "group/app", 3)
            .await
            .unwrap();

        let (base, _rx) = serve_once("400 Bad Request", "nope");
        p.base_url = base;
        assert!(client
            .create_pull_request(&p, "gl-token", "group/app", "a", "b", "t", "d")
            .await
            .is_err());
        let (base, _rx) = serve_once("200 OK", "not-json");
        p.base_url = base;
        assert!(client
            .create_pull_request(&p, "gl-token", "group/app", "a", "b", "t", "d")
            .await
            .is_err());
        let (base, _rx) = serve_once("200 OK", "{}");
        p.base_url = base;
        assert!(client
            .pull_request_merged(&p, "gl-token", "group/app", 3)
            .await
            .is_ok());
        let (base, _rx) = serve_once("200 OK", "not-json");
        p.base_url = base;
        assert!(client
            .pull_request_merged(&p, "gl-token", "group/app", 3)
            .await
            .is_err());

        let (base, _rx) = serve_once("500 Internal Server Error", "boom");
        p.base_url = base;
        assert!(client
            .pull_request_merged(&p, "gl-token", "group/app", 3)
            .await
            .is_err());

        let github = platform("github", "https://github.com", "https");
        let (base, _rx) = serve_once("200 OK", "{}");
        let mut g = github.clone();
        g.base_url = base;
        assert!(client
            .create_pull_request(&g, "t", "a/b", "a", "b", "t", "d")
            .await
            .is_err());
        let (base, _rx) = serve_once("200 OK", r#"{"html_url":"u","number":1}"#);
        g.base_url = base;
        assert!(client.pull_request_merged(&g, "t", "a/b", 1).await.is_ok());

        // Numeric PR fields are required when present in the response schema.
        let (base, _rx) = serve_once("200 OK", r#"{"web_url":"u"}"#);
        p.base_url = base;
        assert!(client
            .create_pull_request(&p, "t", "group/app", "a", "b", "t", "d")
            .await
            .is_err());
        let (base, _rx) = serve_once("200 OK", r#"{"html_url":"u"}"#);
        g.base_url = base;
        assert!(client
            .create_pull_request(&g, "t", "a/b", "a", "b", "t", "d")
            .await
            .is_err());

        // Transport failures surface a readable error without leaking the token.
        let dead = unreachable_base();
        p.base_url = dead.clone();
        let error = client
            .create_pull_request(&p, "tok-leak", "a/b", "a", "b", "t", "d")
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("调用 Git 平台失败"));
        assert!(!error.contains("tok-leak"));
        let error = client
            .pull_request_merged(&p, "tok-leak", "a/b", 1)
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("调用 Git 平台失败"));
        let error = client
            .merge_pull_request(&p, "tok-leak", "a/b", 1)
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("调用 Git 平台失败"));
    }

    #[tokio::test]
    async fn list_issues_projects_github_and_gitlab_responses() {
        let client = GitApiClient::new();
        let github = platform("github", "https://github.com", "https");
        let body = r#"[
            {"number":3,"title":"Fix bug","body":"details","state":"open","labels":[{"name":"bug"}],"html_url":"https://github.com/acme/docs/issues/3"},
            {"number":4,"title":"PR","html_url":"https://github.com/acme/docs/pull/4","pull_request":{}},
            {"number":5,"title":"No body","state":"open","labels":[],"html_url":"https://github.com/acme/docs/issues/5"}
        ]"#;
        let (base, rx) = serve_once("200 OK", body);
        let mut g = github.clone();
        g.base_url = base;
        let issues = client
            .list_issues(&g, "gh-token", "acme/docs")
            .await
            .unwrap();
        assert_eq!(issues.len(), 2);
        assert_eq!(issues[0].number, 3);
        assert_eq!(issues[0].title, "Fix bug");
        assert_eq!(issues[0].body, "details");
        assert_eq!(issues[0].state, "open");
        assert_eq!(issues[0].labels, vec!["bug".to_string()]);
        assert_eq!(issues[0].url, "https://github.com/acme/docs/issues/3");
        assert_eq!(issues[1].body, "");
        let request = rx.recv().unwrap().to_lowercase();
        assert!(
            request.starts_with("get /api/v3/repos/acme/docs/issues?state=open&per_page=50 "),
            "{request}"
        );
        assert!(
            request.contains("authorization: bearer gh-token"),
            "{request}"
        );
        assert!(
            request.contains("accept: application/vnd.github+json"),
            "{request}"
        );

        let gl = platform("gitlab", "https://gitlab.com", "https");
        let body = r#"[
            {"iid":7,"title":"GL issue","description":"desc","state":"opened","labels":["bug",{"name":"ui"}],"web_url":"https://gitlab.com/g/a/-/issues/7"},
            {"iid":8,"title":"Closed","description":"","state":"closed","labels":[],"web_url":"https://gitlab.com/g/a/-/issues/8"}
        ]"#;
        let (base, rx) = serve_once("200 OK", body);
        let mut glp = gl.clone();
        glp.base_url = base;
        let issues = client
            .list_issues(&glp, "gl-token", "group/app")
            .await
            .unwrap();
        assert_eq!(issues.len(), 2);
        assert_eq!(issues[0].number, 7);
        assert_eq!(issues[0].body, "desc");
        assert_eq!(issues[0].state, "open");
        assert_eq!(issues[0].labels, vec!["bug".to_string(), "ui".to_string()]);
        assert_eq!(issues[1].state, "closed");
        let request = rx.recv().unwrap().to_lowercase();
        assert!(
            request
                .starts_with("get /api/v4/projects/group%2fapp/issues?state=opened&per_page=50 "),
            "{request}"
        );
        assert!(request.contains("private-token: gl-token"), "{request}");

        let (base, _rx) = serve_once("200 OK", "[]");
        g.base_url = base;
        assert!(client
            .list_issues(&g, "gh-token", "acme/docs")
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn list_issues_surfaces_readable_errors_without_leaking_tokens() {
        let client = GitApiClient::new();
        let mut github = platform("github", "https://github.com", "https");
        let mut gitlab = platform("gitlab", "https://gitlab.com", "https");

        let (base, _rx) = serve_once("401 Unauthorized", "bad tok-leak");
        github.base_url = base;
        let error = client
            .list_issues(&github, "tok-leak", "acme/docs")
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("拉取 issue 失败"));
        assert!(!error.contains("tok-leak"));

        let (base, _rx) = serve_once("200 OK", "not-json");
        github.base_url = base;
        assert!(client
            .list_issues(&github, "t", "acme/docs")
            .await
            .unwrap_err()
            .to_string()
            .contains("不是合法 JSON"));

        let (base, _rx) = serve_once("200 OK", "{}");
        github.base_url = base;
        assert!(client
            .list_issues(&github, "t", "acme/docs")
            .await
            .unwrap_err()
            .to_string()
            .contains("不是数组"));

        let (base, _rx) = serve_once("200 OK", r#"[{"title":"t","html_url":"u"}]"#);
        github.base_url = base;
        assert!(client
            .list_issues(&github, "t", "acme/docs")
            .await
            .unwrap_err()
            .to_string()
            .contains("缺少 number"));

        let (base, _rx) = serve_once("200 OK", r#"[{"number":1,"title":"t"}]"#);
        github.base_url = base;
        assert!(client
            .list_issues(&github, "t", "acme/docs")
            .await
            .unwrap_err()
            .to_string()
            .contains("缺少 html_url"));

        let (base, _rx) = serve_once("200 OK", r#"[{"number":1,"html_url":"u"}]"#);
        github.base_url = base;
        assert!(client
            .list_issues(&github, "t", "acme/docs")
            .await
            .unwrap_err()
            .to_string()
            .contains("缺少 title"));

        let (base, _rx) = serve_once("200 OK", r#"[{"iid":1,"title":"t","web_url":"u"}]"#);
        gitlab.base_url = base;
        assert_eq!(
            client.list_issues(&gitlab, "t", "g/a").await.unwrap()[0].state,
            ""
        );

        let dead = unreachable_base();
        github.base_url = dead.clone();
        let error = client
            .list_issues(&github, "tok-leak", "acme/docs")
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("拉取 issue 失败"));
        assert!(!error.contains("tok-leak"));
        gitlab.base_url = dead;
        assert!(client
            .list_issues(&gitlab, "tok-leak", "g/a")
            .await
            .unwrap_err()
            .to_string()
            .contains("拉取 issue 失败"));
    }

    #[tokio::test]
    async fn decrypt_token_requires_cipher_and_empty_enc_returns_empty() {
        let cipher = CredentialCipher::new(&[2u8; 32]).unwrap();
        let enc = cipher.encrypt("secret").unwrap();
        let record = GitPlatformRecord {
            id: "p".to_string(),
            name: "p".to_string(),
            kind: "github".to_string(),
            base_url: "https://github.com".to_string(),
            clone_protocol: "https".to_string(),
            credential_enc: enc,
            credential_hint: String::new(),
        };
        assert_eq!(decrypt_git_token(Some(&cipher), &record).unwrap(), "secret");
        assert!(decrypt_git_token(None, &record).is_err());
        let mut empty = record.clone();
        empty.credential_enc.clear();
        assert_eq!(decrypt_git_token(None, &empty).unwrap(), "");
        let pool = crate::db::open_in_memory().await.unwrap();
        assert!(get_git_platform_record(&pool, "missing").await.is_err());
    }
}
