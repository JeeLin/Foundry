//! Official Git platform OAuth access: the browser is sent to GitHub or
//! GitLab, and the Hub exchanges the returned authorization code for a token
//! that is encrypted and stored like any other Git platform credential.

use crate::api::{bad, AppError};
use crate::auth::{random_token, unix_seconds};
use crate::git_platforms::{
    normalize_base_url, validate_kind, validate_protocol, GitPlatform, GitPlatformRequest,
    GitPlatformStore,
};
use axum::extract::{Query, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Json;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const FLOW_TTL_SECS: i64 = 600;

#[derive(Clone, Debug)]
pub struct OAuthConfig {
    pub github_client_id: String,
    pub github_client_secret: String,
    pub gitlab_client_id: String,
    pub gitlab_client_secret: String,
}

impl OAuthConfig {
    /// Builds the OAuth config from a key lookup so tests can supply values
    /// without mutating the process environment.
    pub fn from_lookup<F>(lookup: F) -> Self
    where
        F: Fn(&str) -> Option<String>,
    {
        let read = |key: &str| lookup(key).unwrap_or_default();
        Self {
            github_client_id: read("FDGITHUB_CLIENT_ID"),
            github_client_secret: read("FDGITHUB_CLIENT_SECRET"),
            gitlab_client_id: read("FDGITLAB_CLIENT_ID"),
            gitlab_client_secret: read("FDGITLAB_CLIENT_SECRET"),
        }
    }

    pub fn from_env() -> Self {
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    fn credentials(&self, kind: &str) -> Result<(&str, &str), AppError> {
        let (id, secret, label, env_id, env_secret) = if kind == "github" {
            (
                self.github_client_id.as_str(),
                self.github_client_secret.as_str(),
                "GitHub",
                "FDGITHUB_CLIENT_ID",
                "FDGITHUB_CLIENT_SECRET",
            )
        } else {
            (
                self.gitlab_client_id.as_str(),
                self.gitlab_client_secret.as_str(),
                "GitLab",
                "FDGITLAB_CLIENT_ID",
                "FDGITLAB_CLIENT_SECRET",
            )
        };
        if id.is_empty() || secret.is_empty() {
            return Err(bad(format!(
                "未配置 {label} OAuth App：请设置 {env_id} 与 {env_secret} 后重启 Hub"
            )));
        }
        Ok((id, secret))
    }
}

#[derive(Clone, Debug)]
struct PendingOAuth {
    name: String,
    kind: String,
    base_url: String,
    clone_protocol: String,
    redirect_uri: String,
    return_origin: String,
    expires_at: i64,
}

#[derive(Clone)]
pub struct GitOAuthState {
    platforms: GitPlatformStore,
    config: Arc<OAuthConfig>,
    pending: Arc<Mutex<HashMap<String, PendingOAuth>>>,
    client: reqwest::Client,
}

#[derive(Debug, Deserialize)]
pub struct OAuthStartRequest {
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub clone_protocol: String,
    pub redirect_uri: String,
}

#[derive(Debug, Serialize)]
pub struct OAuthStartResponse {
    pub authorize_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setup: Option<OAuthSetup>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct OAuthSetup {
    pub label: String,
    pub env_id: String,
    pub env_secret: String,
    pub callback_url: String,
    pub create_url: String,
    pub message: String,
}

#[derive(Debug, Deserialize)]
pub struct OAuthCallbackQuery {
    pub code: Option<String>,
    pub state: Option<String>,
    pub error: Option<String>,
}

fn default_base_url(kind: &str) -> &'static str {
    if kind == "github" {
        "https://github.com"
    } else {
        "https://gitlab.com"
    }
}

fn return_origin(redirect_uri: &str) -> Result<String, AppError> {
    let parsed =
        reqwest::Url::parse(redirect_uri).map_err(|_| bad("redirect_uri 必须是合法 URL"))?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err(bad("redirect_uri 必须是 http 或 https"));
    }
    Ok(parsed.origin().ascii_serialization())
}

fn lock_pending(
    pending: &Mutex<HashMap<String, PendingOAuth>>,
) -> std::sync::MutexGuard<'_, HashMap<String, PendingOAuth>> {
    pending
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl GitOAuthState {
    pub fn new(platforms: GitPlatformStore, config: OAuthConfig) -> Self {
        Self {
            platforms,
            config: Arc::new(config),
            pending: Arc::new(Mutex::new(HashMap::new())),
            client: reqwest::Client::new(),
        }
    }

    fn redirect_error(&self, origin: &str) -> Response {
        Redirect::to(&format!("{origin}/?git_oauth=error")).into_response()
    }

    async fn exchange_token(&self, pending: &PendingOAuth, code: &str) -> Result<String, AppError> {
        let (client_id, client_secret) = self.config.credentials(&pending.kind)?;
        let token_url = if pending.kind == "github" {
            format!("{}/login/oauth/access_token", pending.base_url)
        } else {
            format!("{}/oauth/token", pending.base_url)
        };
        let mut body = serde_json::Map::new();
        body.insert("client_id".to_string(), serde_json::json!(client_id));
        body.insert(
            "client_secret".to_string(),
            serde_json::json!(client_secret),
        );
        body.insert("code".to_string(), serde_json::json!(code));
        body.insert(
            "redirect_uri".to_string(),
            serde_json::json!(pending.redirect_uri),
        );
        if pending.kind == "gitlab" {
            body.insert(
                "grant_type".to_string(),
                serde_json::json!("authorization_code"),
            );
        }
        let response = self
            .client
            .post(&token_url)
            .timeout(Duration::from_secs(20))
            .header("Accept", "application/json")
            .json(&body)
            .send()
            .await
            .map_err(|error| bad(format!("OAuth token 请求失败：{error}")))?;
        if !response.status().is_success() {
            return Err(bad(format!(
                "OAuth token 请求被拒绝：HTTP {}",
                response.status()
            )));
        }
        let value: serde_json::Value = response
            .json()
            .await
            .map_err(|error| bad(format!("OAuth token 响应无法解析：{error}")))?;
        if let Some(error) = value.get("error").and_then(|item| item.as_str()) {
            return Err(bad(format!("OAuth 授权失败：{error}")));
        }
        value
            .get("access_token")
            .and_then(|item| item.as_str())
            .map(str::to_string)
            .ok_or_else(|| bad("OAuth 响应缺少 access_token"))
    }
}

pub async fn start(
    State(state): State<GitOAuthState>,
    Json(request): Json<OAuthStartRequest>,
) -> Result<Json<OAuthStartResponse>, AppError> {
    let name = request.name.trim();
    if name.is_empty() || name.len() > 128 || name.contains(char::is_control) {
        return Err(bad("Git 平台名称不能为空或过长"));
    }
    let kind = validate_kind(&request.kind)?.to_string();
    let raw_base = request.base_url.trim();
    let base_url = if raw_base.is_empty() {
        default_base_url(&kind).to_string()
    } else {
        normalize_base_url(raw_base)?
    };
    let clone_protocol = validate_protocol(&request.clone_protocol)?.to_string();
    let return_origin = return_origin(&request.redirect_uri)?;
    let (client_id, _secret) = match state.config.credentials(&kind) {
        Ok(values) => values,
        Err(_) => {
            let (label, env_id, env_secret, create_url) = if kind == "github" {
                (
                    "GitHub",
                    "FDGITHUB_CLIENT_ID",
                    "FDGITHUB_CLIENT_SECRET",
                    "https://github.com/settings/applications/new".to_string(),
                )
            } else {
                (
                    "GitLab",
                    "FDGITLAB_CLIENT_ID",
                    "FDGITLAB_CLIENT_SECRET",
                    format!("{base_url}/-/profile/applications"),
                )
            };
            return Ok(Json(OAuthStartResponse {
                authorize_url: String::new(),
                setup: Some(OAuthSetup {
                    label: label.to_string(),
                    env_id: env_id.to_string(),
                    env_secret: env_secret.to_string(),
                    callback_url: request.redirect_uri.clone(),
                    create_url,
                    message: format!(
                        "未配置 {label} OAuth App：请先创建应用，回调地址填写 {}，再设置环境变量 {env_id} 与 {env_secret} 后重启 Hub",
                        request.redirect_uri
                    ),
                }),
            }));
        }
    };

    let (authorize_endpoint, scope) = if kind == "github" {
        ("/login/oauth/authorize", "repo")
    } else {
        ("/oauth/authorize", "api")
    };
    let flow_state = random_token();
    let mut url = reqwest::Url::parse(&format!("{base_url}{authorize_endpoint}"))
        .map_err(|error| bad(format!("无法构造授权地址：{error}")))?;
    {
        let mut query = url.query_pairs_mut();
        query.append_pair("client_id", client_id);
        query.append_pair("redirect_uri", &request.redirect_uri);
        query.append_pair("response_type", "code");
        query.append_pair("scope", scope);
        query.append_pair("state", &flow_state);
    }
    let now = unix_seconds();
    let mut pending = lock_pending(&state.pending);
    pending.retain(|_, item| item.expires_at > now);
    pending.insert(
        flow_state,
        PendingOAuth {
            name: name.to_string(),
            kind,
            base_url,
            clone_protocol,
            redirect_uri: request.redirect_uri,
            return_origin,
            expires_at: now + FLOW_TTL_SECS,
        },
    );
    Ok(Json(OAuthStartResponse {
        authorize_url: url.to_string(),
        setup: None,
    }))
}

pub async fn callback(
    State(state): State<GitOAuthState>,
    Query(query): Query<OAuthCallbackQuery>,
) -> Result<Response, AppError> {
    let flow_state = query
        .state
        .as_deref()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| bad("OAuth 回调缺少 state"))?;
    let pending = lock_pending(&state.pending).remove(flow_state);
    let pending = pending.ok_or_else(|| bad("OAuth state 无效或已过期"))?;
    if pending.expires_at <= unix_seconds() {
        return Err(bad("OAuth state 已过期"));
    }
    if query.error.is_some() {
        return Ok(state.redirect_error(&pending.return_origin));
    }
    let Some(code) = query.code.as_deref().filter(|value| !value.is_empty()) else {
        return Ok(state.redirect_error(&pending.return_origin));
    };
    let token = match state.exchange_token(&pending, code).await {
        Ok(token) => token,
        Err(error) => {
            tracing::warn!(%error, "git platform OAuth token exchange failed");
            return Ok(state.redirect_error(&pending.return_origin));
        }
    };
    let created: GitPlatform = match state
        .platforms
        .create(GitPlatformRequest {
            name: pending.name,
            kind: pending.kind,
            base_url: pending.base_url,
            credential: Some(token),
            clone_protocol: pending.clone_protocol,
        })
        .await
    {
        Ok(platform) => platform,
        Err(error) => {
            tracing::warn!(%error, "git platform OAuth create failed");
            return Ok(state.redirect_error(&pending.return_origin));
        }
    };
    Ok(Redirect::to(&format!(
        "{}/?git_oauth=ok&git_platform={}",
        pending.return_origin, created.id
    ))
    .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::CredentialCipher;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;
    use std::thread;

    fn config() -> OAuthConfig {
        OAuthConfig {
            github_client_id: "gh-id".to_string(),
            github_client_secret: "gh-secret".to_string(),
            gitlab_client_id: "gl-id".to_string(),
            gitlab_client_secret: "gl-secret".to_string(),
        }
    }

    async fn state_with(config: OAuthConfig) -> GitOAuthState {
        let cipher = CredentialCipher::new(&[6u8; 32]).unwrap();
        let store = GitPlatformStore::new(crate::db::open_in_memory().await.unwrap(), cipher);
        GitOAuthState::new(store, config)
    }

    fn start_request(kind: &str, base: &str) -> OAuthStartRequest {
        OAuthStartRequest {
            name: format!("{kind} platform"),
            kind: kind.to_string(),
            base_url: base.to_string(),
            clone_protocol: String::new(),
            redirect_uri: "http://hub.local:8080/api/git-platforms/oauth/callback".to_string(),
        }
    }

    fn flow_state(authorize_url: &str) -> String {
        let parsed = reqwest::Url::parse(authorize_url).unwrap();
        parsed
            .query_pairs()
            .find(|(key, _)| key == "state")
            .map(|(_, value)| value.into_owned())
            .unwrap()
    }

    fn serve_once(status: &str, body: &str) -> (String, mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = mpsc::channel();
        let status = status.to_string();
        let body = body.to_string();
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0u8; 16384];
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

    #[test]
    fn oauth_lock_recovers_from_poisoning() {
        let pending = Mutex::new(HashMap::new());
        let poisoned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = pending.lock().unwrap();
            panic!("poison the lock");
        }));
        assert!(poisoned.is_err());
        assert!(lock_pending(&pending).is_empty());
    }

    #[test]
    fn oauth_config_reads_the_environment() {
        let values = HashMap::from([
            ("FDGITHUB_CLIENT_ID", "gh-id-env"),
            ("FDGITHUB_CLIENT_SECRET", "gh-secret-env"),
            ("FDGITLAB_CLIENT_ID", "gl-id-env"),
            ("FDGITLAB_CLIENT_SECRET", "gl-secret-env"),
        ]);
        let cfg = OAuthConfig::from_lookup(|key| values.get(key).map(|value| (*value).to_string()));
        assert_eq!(cfg.github_client_id, "gh-id-env");
        assert_eq!(cfg.github_client_secret, "gh-secret-env");
        assert_eq!(cfg.gitlab_client_id, "gl-id-env");
        assert_eq!(cfg.gitlab_client_secret, "gl-secret-env");

        let empty = OAuthConfig::from_lookup(|_| None);
        assert_eq!(empty.github_client_id, "");
        assert_eq!(empty.github_client_secret, "");
        assert_eq!(empty.gitlab_client_id, "");
        assert_eq!(empty.gitlab_client_secret, "");
    }

    #[tokio::test]
    async fn oauth_start_builds_authorize_urls_and_validates_inputs() {
        let state = state_with(config()).await;
        let github = start(State(state.clone()), Json(start_request("github", "")))
            .await
            .unwrap();
        assert!(github
            .authorize_url
            .starts_with("https://github.com/login/oauth/authorize?"));
        assert!(github.authorize_url.contains("client_id=gh-id"));
        assert!(github.authorize_url.contains("scope=repo"));
        assert!(github.authorize_url.contains("response_type=code"));
        assert!(github.authorize_url.contains("state="));

        let gitlab = start(
            State(state.clone()),
            Json(start_request("gitlab", "https://gitlab.example.com/")),
        )
        .await
        .unwrap();
        assert!(gitlab
            .authorize_url
            .starts_with("https://gitlab.example.com/oauth/authorize?"));
        assert!(gitlab.authorize_url.contains("client_id=gl-id"));
        assert!(gitlab.authorize_url.contains("scope=api"));

        let gitlab_default = start(State(state.clone()), Json(start_request("gitlab", "")))
            .await
            .unwrap();
        assert!(gitlab_default
            .authorize_url
            .starts_with("https://gitlab.com/oauth/authorize?"));

        let mut bad_name = start_request("github", "");
        bad_name.name = "   ".to_string();
        assert!(start(State(state.clone()), Json(bad_name)).await.is_err());
        let mut bad_kind = start_request("github", "");
        bad_kind.kind = "svn".to_string();
        assert!(start(State(state.clone()), Json(bad_kind)).await.is_err());
        let bad_base = start_request("github", "ftp://example.com");
        assert!(start(State(state.clone()), Json(bad_base)).await.is_err());
        let malformed_base = start_request("github", "http://[");
        assert!(start(State(state.clone()), Json(malformed_base))
            .await
            .is_err());
        let mut bad_protocol = start_request("github", "");
        bad_protocol.clone_protocol = "file".to_string();
        assert!(start(State(state.clone()), Json(bad_protocol))
            .await
            .is_err());
        let mut bad_redirect = start_request("github", "");
        bad_redirect.redirect_uri = "not-a-url".to_string();
        assert!(start(State(state.clone()), Json(bad_redirect))
            .await
            .is_err());
        let mut bad_scheme = start_request("github", "");
        bad_scheme.redirect_uri = "file:///tmp/cb".to_string();
        assert!(start(State(state.clone()), Json(bad_scheme)).await.is_err());
        let no_credentials = state_with(OAuthConfig {
            github_client_id: String::new(),
            github_client_secret: String::new(),
            gitlab_client_id: String::new(),
            gitlab_client_secret: String::new(),
        })
        .await;
        let github_setup = start(
            State(no_credentials.clone()),
            Json(start_request("github", "")),
        )
        .await
        .unwrap()
        .0
        .setup
        .unwrap();
        assert_eq!(github_setup.label, "GitHub");
        assert_eq!(github_setup.env_id, "FDGITHUB_CLIENT_ID");
        assert_eq!(github_setup.env_secret, "FDGITHUB_CLIENT_SECRET");
        assert_eq!(
            github_setup.create_url,
            "https://github.com/settings/applications/new"
        );
        assert_eq!(
            github_setup.callback_url,
            "http://hub.local:8080/api/git-platforms/oauth/callback"
        );
        let gitlab_setup = start(
            State(no_credentials),
            Json(start_request("gitlab", "https://gitlab.example.com/")),
        )
        .await
        .unwrap()
        .0
        .setup
        .unwrap();
        assert_eq!(gitlab_setup.label, "GitLab");
        assert_eq!(gitlab_setup.env_id, "FDGITLAB_CLIENT_ID");
        assert_eq!(
            gitlab_setup.create_url,
            "https://gitlab.example.com/-/profile/applications"
        );
    }

    #[tokio::test]
    async fn oauth_callback_exchanges_github_and_gitlab_codes_for_platforms() {
        for kind in ["github", "gitlab"] {
            let (upstream, received) = serve_once("200 OK", r#"{"access_token":"oauth-token"}"#);
            let state = state_with(config()).await;
            let started = start(State(state.clone()), Json(start_request(kind, &upstream)))
                .await
                .unwrap();
            let flow = flow_state(&started.authorize_url);
            let response = callback(
                State(state.clone()),
                Query(OAuthCallbackQuery {
                    code: Some("code-1".to_string()),
                    state: Some(flow),
                    error: None,
                }),
            )
            .await
            .unwrap();
            assert_eq!(response.status(), 303);
            let location = response
                .headers()
                .get("location")
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default()
                .to_string();
            assert!(location.starts_with("http://hub.local:8080/?git_oauth=ok&git_platform="));
            let request = received.recv().unwrap();
            assert!(request.contains("client_secret"));
            assert!(request.contains("code-1"));
            if kind == "gitlab" {
                assert!(request.contains("authorization_code"));
            }
            let platforms = state.platforms.list().await.unwrap();
            assert_eq!(platforms.len(), 1);
            assert_eq!(platforms[0].kind, kind);
            assert!(platforms[0].credential_hint.contains("已保存"));
        }
    }

    #[tokio::test]
    async fn oauth_callback_redirects_errors_and_rejects_bad_states() {
        let state = state_with(config()).await;
        assert!(callback(
            State(state.clone()),
            Query(OAuthCallbackQuery {
                code: None,
                state: None,
                error: None,
            }),
        )
        .await
        .is_err());
        assert!(callback(
            State(state.clone()),
            Query(OAuthCallbackQuery {
                code: None,
                state: Some("unknown".to_string()),
                error: None,
            }),
        )
        .await
        .is_err());

        // error from the provider
        let started = start(
            State(state.clone()),
            Json(start_request("github", "https://github.com")),
        )
        .await
        .unwrap();
        let response = callback(
            State(state.clone()),
            Query(OAuthCallbackQuery {
                code: None,
                state: Some(flow_state(&started.authorize_url)),
                error: Some("access_denied".to_string()),
            }),
        )
        .await
        .unwrap();
        assert_eq!(response.status(), 303);
        assert_eq!(
            response.headers().get("location").unwrap(),
            "http://hub.local:8080/?git_oauth=error"
        );

        // no code after a valid state
        let started = start(
            State(state.clone()),
            Json(start_request("github", "https://github.com")),
        )
        .await
        .unwrap();
        let response = callback(
            State(state.clone()),
            Query(OAuthCallbackQuery {
                code: None,
                state: Some(flow_state(&started.authorize_url)),
                error: None,
            }),
        )
        .await
        .unwrap();
        assert_eq!(response.status(), 303);
        assert_eq!(
            response.headers().get("location").unwrap(),
            "http://hub.local:8080/?git_oauth=error"
        );

        // expired state
        let started = start(
            State(state.clone()),
            Json(start_request("github", "https://github.com")),
        )
        .await
        .unwrap();
        let flow = flow_state(&started.authorize_url);
        lock_pending(&state.pending)
            .get_mut(&flow)
            .unwrap()
            .expires_at = 0;
        assert!(callback(
            State(state.clone()),
            Query(OAuthCallbackQuery {
                code: Some("code".to_string()),
                state: Some(flow),
                error: None,
            }),
        )
        .await
        .is_err());

        // token endpoint rejects with HTTP error
        let (upstream, _rx) = serve_once("500 Internal Server Error", "{}");
        let started = start(
            State(state.clone()),
            Json(start_request("github", &upstream)),
        )
        .await
        .unwrap();
        let response = callback(
            State(state.clone()),
            Query(OAuthCallbackQuery {
                code: Some("code".to_string()),
                state: Some(flow_state(&started.authorize_url)),
                error: None,
            }),
        )
        .await
        .unwrap();
        assert_eq!(response.status(), 303);
        assert_eq!(
            response.headers().get("location").unwrap(),
            "http://hub.local:8080/?git_oauth=error"
        );

        // token endpoint returns an error object
        let (upstream, _rx) = serve_once("200 OK", r#"{"error":"bad_verification_code"}"#);
        let started = start(
            State(state.clone()),
            Json(start_request("gitlab", &upstream)),
        )
        .await
        .unwrap();
        let response = callback(
            State(state.clone()),
            Query(OAuthCallbackQuery {
                code: Some("code".to_string()),
                state: Some(flow_state(&started.authorize_url)),
                error: None,
            }),
        )
        .await
        .unwrap();
        assert_eq!(response.status(), 303);
        assert_eq!(
            response.headers().get("location").unwrap(),
            "http://hub.local:8080/?git_oauth=error"
        );

        // token endpoint returns invalid JSON
        let (upstream, _rx) = serve_once("200 OK", "not-json");
        let started = start(
            State(state.clone()),
            Json(start_request("github", &upstream)),
        )
        .await
        .unwrap();
        let response = callback(
            State(state.clone()),
            Query(OAuthCallbackQuery {
                code: Some("code".to_string()),
                state: Some(flow_state(&started.authorize_url)),
                error: None,
            }),
        )
        .await
        .unwrap();
        assert_eq!(response.status(), 303);
        assert_eq!(
            response.headers().get("location").unwrap(),
            "http://hub.local:8080/?git_oauth=error"
        );

        // token endpoint is unreachable
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let unreachable = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let started = start(
            State(state.clone()),
            Json(start_request("github", &unreachable)),
        )
        .await
        .unwrap();
        let response = callback(
            State(state.clone()),
            Query(OAuthCallbackQuery {
                code: Some("code".to_string()),
                state: Some(flow_state(&started.authorize_url)),
                error: None,
            }),
        )
        .await
        .unwrap();
        assert_eq!(response.status(), 303);
        assert_eq!(
            response.headers().get("location").unwrap(),
            "http://hub.local:8080/?git_oauth=error"
        );

        // token endpoint returns no access_token
        let (upstream, _rx) = serve_once("200 OK", "{}");
        let started = start(
            State(state.clone()),
            Json(start_request("github", &upstream)),
        )
        .await
        .unwrap();
        let response = callback(
            State(state.clone()),
            Query(OAuthCallbackQuery {
                code: Some("code".to_string()),
                state: Some(flow_state(&started.authorize_url)),
                error: None,
            }),
        )
        .await
        .unwrap();
        assert_eq!(response.status(), 303);
        assert_eq!(
            response.headers().get("location").unwrap(),
            "http://hub.local:8080/?git_oauth=error"
        );

        // duplicate platform name during creation
        let (upstream, _rx) = serve_once("200 OK", r#"{"access_token":"oauth-token"}"#);
        let started = start(
            State(state.clone()),
            Json(OAuthStartRequest {
                name: "dupe".to_string(),
                ..start_request("github", &upstream)
            }),
        )
        .await
        .unwrap();
        state
            .platforms
            .create(GitPlatformRequest {
                name: "dupe".to_string(),
                kind: "github".to_string(),
                base_url: "https://github.com".to_string(),
                credential: Some("existing".to_string()),
                clone_protocol: "https".to_string(),
            })
            .await
            .unwrap();
        let response = callback(
            State(state),
            Query(OAuthCallbackQuery {
                code: Some("code".to_string()),
                state: Some(flow_state(&started.authorize_url)),
                error: None,
            }),
        )
        .await
        .unwrap();
        assert_eq!(response.status(), 303);
        assert_eq!(
            response.headers().get("location").unwrap(),
            "http://hub.local:8080/?git_oauth=error"
        );
    }
}
