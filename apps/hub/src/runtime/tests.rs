#[cfg(test)]
mod route_tests {
    use super::super::routes::*;
    use super::super::state::*;
    use axum::body::Body;
    use axum::http::Request;
    use axum::routing::{get, post};
    use axum::Router;
    use identity::KeyPair;
    use protocol::{AgentReportRequest, NODE_KEY_HEADER, NODE_SIGNATURE_HEADER};
    use tower::ServiceExt;

    async fn app() -> (RuntimeState, Router) {
        let pool = crate::db::open_in_memory().await.unwrap();
        let runtime = RuntimeState::from_pool(pool.clone());
        sqlx::raw_sql("INSERT INTO environments (name) VALUES ('主环境');")
            .execute(&pool)
            .await
            .unwrap();
        let router = Router::new()
            .route("/api/nodes", get(nodes))
            .route("/api/nodes/:id/logs", get(node_logs))
            .route("/api/nodes/join", post(join))
            .route("/api/nodes/heartbeat", post(heartbeat))
            .route("/api/nodes/agents", post(report_agents))
            .route("/api/nodes/sessions", post(report_sessions))
            .route("/api/nodes/events", post(report_events))
            .route(protocol::NODE_PLAN_PATH, post(report_plan))
            .route(protocol::NODE_PERMISSION_PATH, post(report_permission))
            .route("/api/nodes/registry", get(node_registry))
            .route(protocol::NODE_TUNNEL_PATH, get(tunnel))
            .route("/api/nodes/registry/bins", get(node_manual_bins))
            .route("/api/nodes/tokens", get(list_tokens).post(create_token))
            .route("/api/nodes/tokens/revoke", post(revoke_token))
            .route("/api/registry", get(registry))
            .route("/api/registry/refresh", post(refresh_registry))
            .route("/api/registry/scan", post(request_scan))
            .route("/api/registry/bin", post(add_manual_bin))
            .route("/api/sessions", get(sessions).post(create_session))
            .route("/api/attachments", post(upload_attachment))
            .route(
                "/api/sessions/:id/attachments",
                post(upload_session_attachment),
            )
            .route("/api/projects/:id/issues", get(list_project_issues))
            .route("/api/sessions/importable", get(importable_sessions))
            .route("/api/sessions/import", post(import_session))
            .route("/api/sessions/resume", post(resume_session))
            .route("/api/session-options", get(session_options))
            .route("/api/sessions/:id/events", get(session_events))
            .route("/api/sessions/:id/steps", get(session_steps))
            .route("/api/sessions/:id/complete", post(complete_session))
            .route("/api/sessions/:id/handoff", post(handoff_session))
            .route("/api/sessions/:id/switch-model", post(switch_session_model))
            .route("/api/sessions/:id/switch-agent", post(switch_session_agent))
            .route("/api/sessions/:id/sync-branch", post(sync_session_branch))
            .route("/api/sessions/:id/merge", post(merge_session))
            .route("/api/sessions/:id/cleanup-worktree", post(cleanup_worktree))
            .route("/api/sessions/:id/archive", post(archive_session))
            .route("/api/sessions/:id/restore", post(restore_session))
            .route("/api/sessions/:id", axum::routing::delete(delete_session))
            .route("/api/sessions/:id/permission", get(session_permission))
            .route(
                "/api/sessions/:id/permission/decision",
                post(decide_permission),
            )
            .route("/api/sessions/:id/bypass", post(toggle_bypass))
            .route("/api/notifications", get(notifications))
            .route("/api/notifications/read-all", post(read_all))
            .route("/api/audit", get(audit))
            .with_state(runtime.clone());
        (runtime, router)
    }

    fn key() -> KeyPair {
        KeyPair::from_bytes([3u8; 32])
    }

    fn other_key() -> KeyPair {
        KeyPair::from_bytes([4u8; 32])
    }

    /// A request with explicit headers, for the cases that must send a wrong
    /// key or signature instead of a correctly signed one.
    fn raw_request(method: &str, uri: &str, headers: &[(&str, &str)], body: &str) -> Request<Body> {
        let mut builder = Request::builder().method(method).uri(uri);
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        builder.body(Body::from(body.to_string())).unwrap()
    }

    async fn post_body(router: &Router, uri: &str, body: &str) -> axum::response::Response {
        router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(uri)
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    async fn signed_post(
        router: &Router,
        uri: &str,
        body: &str,
        key: &KeyPair,
    ) -> axum::response::Response {
        router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(uri)
                    .header("content-type", "application/json")
                    .header(NODE_KEY_HEADER, key.public_hex())
                    .header(
                        NODE_SIGNATURE_HEADER,
                        key.sign(&protocol::signing_payload("POST", uri, body.as_bytes())),
                    )
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    async fn signed_get(router: &Router, uri: &str, key: &KeyPair) -> axum::response::Response {
        router
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(uri)
                    .header(NODE_KEY_HEADER, key.public_hex())
                    .header(
                        NODE_SIGNATURE_HEADER,
                        key.sign(&protocol::signing_payload("GET", uri, b"")),
                    )
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    async fn get_body(router: &Router, uri: &str) -> axum::response::Response {
        router
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap()
    }

    async fn json<T: serde::de::DeserializeOwned>(response: axum::response::Response) -> T {
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    async fn join_node(router: &Router, runtime: &RuntimeState, key: &KeyPair) {
        let token = runtime.create_token("主环境").await.unwrap().token;
        let body = format!(r#"{{"token":"{token}","node_name":"devbox"}}"#);
        assert_eq!(
            signed_post(router, "/api/nodes/join", &body, key)
                .await
                .status(),
            200
        );
    }

    #[tokio::test]
    async fn node_routes_cover_join_and_projection() {
        let (runtime, router) = app().await;
        let key = key();
        let token = runtime.create_token("主环境").await.unwrap().token;
        let join = format!(r#"{{"token":"{token}","node_name":"devbox"}}"#);
        assert_eq!(
            signed_post(&router, "/api/nodes/join", &join, &key)
                .await
                .status(),
            200
        );
        // A restart of the registered node is key-authenticated: the spent
        // token still returns 200 and no new admission is needed.
        assert_eq!(
            signed_post(&router, "/api/nodes/join", &join, &key)
                .await
                .status(),
            200
        );
        // For an unregistered key the same token stays one-time.
        let stranger = other_key();
        assert_eq!(
            signed_post(&router, "/api/nodes/join", &join, &stranger)
                .await
                .status(),
            400
        );
        let nodes: Vec<NodeProjection> = json(get_body(&router, "/api/nodes").await).await;
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].name, "devbox");
        assert_eq!(nodes[0].fingerprint, key.fingerprint());

        let log_body = r#"{"node_name":"devbox","last_scan_epoch":0,"log_tail":"line one\nline two\nline three"}"#;
        assert_eq!(
            signed_post(&router, "/api/nodes/heartbeat", log_body, &key)
                .await
                .status(),
            200
        );
        let logs = get_body(&router, "/api/nodes/devbox/logs?limit=2").await;
        let logs: NodeLogs = json(logs).await;
        assert_eq!(logs.node, "devbox");
        assert_eq!(logs.lines, vec!["line two", "line three"]);
        assert!(logs.has_more);
        assert_eq!(logs.total, 3);
    }

    #[tokio::test]
    async fn node_requests_require_a_valid_signature() {
        let (runtime, router) = app().await;
        let key = key();
        join_node(&router, &runtime, &key).await;
        let body = r#"{"node_name":"devbox","last_scan_epoch":0}"#;
        assert_eq!(
            post_body(&router, "/api/nodes/heartbeat", body)
                .await
                .status(),
            401
        );
        let bad_signature = router
            .clone()
            .oneshot(raw_request(
                "POST",
                "/api/nodes/heartbeat",
                &[
                    ("content-type", "application/json"),
                    (NODE_KEY_HEADER, &key.public_hex()),
                    (NODE_SIGNATURE_HEADER, &"00".repeat(64)),
                ],
                body,
            ))
            .await
            .unwrap();
        assert_eq!(bad_signature.status(), 401);
        let malformed_key = router
            .clone()
            .oneshot(raw_request(
                "POST",
                "/api/nodes/heartbeat",
                &[
                    ("content-type", "application/json"),
                    (NODE_KEY_HEADER, "not-a-key"),
                    (NODE_SIGNATURE_HEADER, "00"),
                ],
                body,
            ))
            .await
            .unwrap();
        assert_eq!(malformed_key.status(), 401);
        let other = other_key();
        assert_eq!(
            signed_post(&router, "/api/nodes/heartbeat", body, &other)
                .await
                .status(),
            400
        );
        assert_eq!(
            signed_post(
                &router,
                "/api/nodes/heartbeat",
                r#"{"node_name":"other","last_scan_epoch":0}"#,
                &key
            )
            .await
            .status(),
            400
        );
        assert_eq!(
            signed_post(&router, "/api/nodes/heartbeat", "not-json", &key)
                .await
                .status(),
            400
        );
        assert_eq!(
            signed_post(&router, "/api/nodes/heartbeat", body, &key)
                .await
                .status(),
            200
        );
        // A GET has no body, so the path is the only thing binding it: a
        // signature over an empty payload must not authorize the request.
        let body_only = router
            .clone()
            .oneshot(raw_request(
                "GET",
                "/api/nodes/registry",
                &[
                    (NODE_KEY_HEADER, &key.public_hex()),
                    (
                        NODE_SIGNATURE_HEADER,
                        &key.sign(&protocol::signing_payload("GET", "", b"")),
                    ),
                ],
                "",
            ))
            .await
            .unwrap();
        assert_eq!(body_only.status(), 401);
        assert_eq!(
            signed_get(&router, "/api/nodes/registry", &key)
                .await
                .status(),
            200
        );
    }

    #[tokio::test]
    async fn a_signed_request_cannot_be_replayed_against_another_route() {
        let (runtime, router) = app().await;
        let key = key();
        let token = runtime.create_token("主环境").await.unwrap().token;
        let join = format!(r#"{{"token":"{token}","node_name":"devbox"}}"#);
        assert_eq!(
            signed_post(&router, "/api/nodes/join", &join, &key)
                .await
                .status(),
            200
        );
        // The body is valid for both routes: HeartbeatRequest ignores the
        // unknown `token` field and defaults `last_scan_epoch`.
        let signature = key.sign(&protocol::signing_payload(
            "POST",
            "/api/nodes/join",
            join.as_bytes(),
        ));
        let replayed = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/nodes/heartbeat")
                    .header("content-type", "application/json")
                    .header(NODE_KEY_HEADER, key.public_hex())
                    .header(NODE_SIGNATURE_HEADER, signature)
                    .body(Body::from(join))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(replayed.status(), 401);
    }

    #[tokio::test]
    async fn rejoin_keeps_existing_node_projection() {
        let (runtime, router) = app().await;
        let key = key();
        join_node(&router, &runtime, &key).await;
        assert_eq!(
            signed_post(
                &router,
                "/api/nodes/agents",
                r#"{"node_name":"devbox","agents":[{"id":"a","name":"Amp","status":"能用","fd_node":"devbox"}]}"#,
                &key
            )
            .await
            .status(),
            200
        );
        join_node(&router, &runtime, &key).await;
        let nodes: Vec<NodeProjection> = json(get_body(&router, "/api/nodes").await).await;
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].agents.len(), 1);
    }

    #[tokio::test]
    async fn registry_reads_require_a_joined_node() {
        let (_runtime, router) = app().await;
        let key = key();
        // A valid signature from a key that never joined must not expose the
        // registry or the manual bin paths.
        assert_eq!(
            signed_get(&router, "/api/nodes/registry", &key)
                .await
                .status(),
            401
        );
        assert_eq!(
            signed_get(&router, "/api/nodes/registry/bins", &key)
                .await
                .status(),
            401
        );
    }

    /// Serves one registry document from a stub server and returns its URL.
    async fn stub_registry(body: &'static str, status: u16) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = Router::new().route(
            "/registry.json",
            get(move || async move { (axum::http::StatusCode::from_u16(status).unwrap(), body) }),
        );
        tokio::spawn(async move {
            if let Err(error) = axum::serve(listener, app).await {
                eprintln!("stub registry server failed: {error}");
            }
        });
        format!("http://{address}/registry.json")
    }

    #[tokio::test]
    async fn registry_refresh_pulls_and_keeps_the_old_cache_on_failure() {
        let (runtime, _) = app().await;
        let ok = stub_registry(
            r#"{"agents":[{"id":"opencode","name":"OpenCode","version":"2.0","distribution":{"binary":{},"npx":{}}}]}"#,
            200,
        )
        .await;
        let runtime = runtime.with_registry_fetch(reqwest::Client::new(), &ok);
        let router = Router::new()
            .route("/api/registry", get(registry))
            .route("/api/registry/refresh", post(refresh_registry))
            .with_state(runtime.clone());
        let response = post_body(&router, "/api/registry/refresh", "").await;
        assert_eq!(response.status(), 200);
        let body: serde_json::Value = json(response).await;
        assert_eq!(body["count"], 1);
        let entries: Vec<acp::RegistryEntry> = json(get_body(&router, "/api/registry").await).await;
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, "opencode");
        assert_eq!(entries[0].distribution, "binary");

        let down = stub_registry("down", 503).await;
        let failing = runtime.with_registry_fetch(reqwest::Client::new(), &down);
        let router = Router::new()
            .route("/api/registry", get(registry))
            .route("/api/registry/refresh", post(refresh_registry))
            .with_state(failing);
        let response = post_body(&router, "/api/registry/refresh", "").await;
        assert_eq!(response.status(), 400);
        let body: serde_json::Value = json(response).await;
        assert!(body["error"]
            .as_str()
            .unwrap_or_default()
            .contains("HTTP 503"));
        // The old cache survives a failed refresh.
        let entries: Vec<acp::RegistryEntry> = json(get_body(&router, "/api/registry").await).await;
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, "opencode");
    }

    #[tokio::test]
    async fn runtime_routes_cover_registry_sessions_and_events() {
        let (runtime, router) = app().await;
        let key = key();
        join_node(&router, &runtime, &key).await;
        assert_eq!(
            signed_post(
                &router,
                "/api/nodes/heartbeat",
                r#"{"node_name":"devbox","last_scan_epoch":0}"#,
                &key
            )
            .await
            .status(),
            200
        );
        assert_eq!(
            signed_post(
                &router,
                "/api/nodes/agents",
                r#"{"node_name":"devbox","agents":[{"id":"a","name":"Amp","status":"能用","fd_node":"devbox"}]}"#,
                &key
            )
            .await
            .status(),
            200
        );
        assert_eq!(
            signed_post(
                &router,
                "/api/nodes/sessions",
                r#"{"node_name":"devbox","sessions":[{"id":"s1","title":"会话","cwd":"/tmp"}]}"#,
                &key
            )
            .await
            .status(),
            200
        );
        assert_eq!(get_body(&router, "/api/sessions").await.status(), 200);
        let options_response = get_body(&router, "/api/session-options?agent=a").await;
        let options_status = options_response.status();
        let options_bytes = axum::body::to_bytes(options_response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(
            options_status,
            200,
            "{}",
            String::from_utf8_lossy(&options_bytes)
        );
        let options: serde_json::Value = serde_json::from_slice(&options_bytes).unwrap();
        assert_eq!(options["agents"][0], "a");
        assert_eq!(options["preview"]["can_submit"], true);
        assert_eq!(options["preview"]["node"], "devbox");
        let rejected = post_body(
            &router,
            "/api/sessions",
            r#"{"message":"你好","agent":"opencode","node":"devbox"}"#,
        )
        .await;
        assert_eq!(rejected.status(), 400);
        assert_eq!(
            json::<serde_json::Value>(rejected).await["error"],
            serde_json::json!("节点 devbox 没有可用的 opencode")
        );
        let created = post_body(
            &router,
            "/api/sessions",
            r#"{"message":"你好","agent":"a","node":"devbox"}"#,
        )
        .await;
        assert_eq!(created.status(), 200);
        let created: serde_json::Value = json(created).await;
        assert_eq!(created["session"]["node"], "devbox");
        assert_eq!(created["event"]["kind"], "user");
        let session_id = created["session"]["id"].as_str().unwrap().to_string();
        let events: serde_json::Value =
            json(get_body(&router, &format!("/api/sessions/{session_id}/events")).await).await;
        assert_eq!(events[0]["body"], "你好");
        assert_eq!(
            get_body(&router, "/api/sessions/missing/events")
                .await
                .status(),
            400
        );
        assert_eq!(
            post_body(
                &router,
                "/api/sessions/resume",
                r#"{"session_id":"s1","fd_node":"devbox","fd_agent":"opencode"}"#,
            )
            .await
            .status(),
            200
        );
        assert_eq!(get_body(&router, "/api/registry").await.status(), 200);
        let bins: Vec<String> =
            json(signed_get(&router, "/api/nodes/registry/bins", &key).await).await;
        assert!(bins.is_empty());
        // A signature made for a different path must not authorize this one.
        let forged = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/nodes/registry")
                    .header(NODE_KEY_HEADER, key.public_hex())
                    .header(
                        NODE_SIGNATURE_HEADER,
                        key.sign(&protocol::signing_payload(
                            "GET",
                            "/api/nodes/registry/bins",
                            b"",
                        )),
                    )
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(forged.status(), 401);
        assert_eq!(
            post_body(&router, "/api/registry/scan", "").await.status(),
            200
        );
        assert_eq!(
            post_body(&router, "/api/registry/bin", r#"{"bin":"missing"}"#)
                .await
                .status(),
            200
        );
        let bins = runtime.manual_bins().await.unwrap();
        assert_eq!(bins, vec!["missing".to_string()]);
        assert_eq!(get_body(&router, "/api/notifications").await.status(), 200);
        assert_eq!(
            post_body(&router, "/api/notifications/read-all", "")
                .await
                .status(),
            200
        );
        assert_eq!(get_body(&router, "/api/audit").await.status(), 200);
    }

    #[tokio::test]
    async fn project_issues_route_requires_a_git_binding() {
        let (runtime, router) = app().await;
        sqlx::query(
            "INSERT INTO projects (id, name, environments, defaults, created_at, updated_at) VALUES ('p', 'P', '[\"主环境\"]', '{}', 1, 1)",
        )
        .execute(runtime.pool())
        .await
        .unwrap();
        let response = get_body(&router, "/api/projects/p/issues").await;
        assert_eq!(response.status(), 400);
        let body: serde_json::Value = json(response).await;
        assert!(body["error"].as_str().unwrap().contains("未绑定"));
        assert_eq!(
            get_body(&router, "/api/projects/missing/issues")
                .await
                .status(),
            400
        );
    }

    #[tokio::test]
    async fn token_revoke_route_returns_bad_request_when_missing() {
        let (_runtime, router) = app().await;
        let response = post_body(&router, "/api/nodes/tokens/revoke", r#"{"id":999}"#).await;
        assert_eq!(response.status(), 400);
    }

    #[tokio::test]
    async fn discovered_sessions_are_listed_and_imported_once() {
        let (runtime, router) = app().await;
        let key = key();
        join_node(&router, &runtime, &key).await;
        let report = serde_json::json!({
            "node_name": "devbox",
            "sessions": [{
                "id": "agent-old",
                "title": "节点旧会话",
                "cwd": "/work/agent-old",
                "fd_agent": "opencode",
                "fd_updated_at": 1700000000
            }]
        })
        .to_string();
        assert_eq!(
            signed_post(&router, "/api/nodes/sessions", &report, &key)
                .await
                .status(),
            200
        );
        let listed: Vec<ImportableSession> =
            json(get_body(&router, "/api/sessions/importable").await).await;
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, "agent-old");
        assert_eq!(listed[0].node, "devbox");
        assert_eq!(listed[0].agent, "opencode");
        assert_eq!(listed[0].environment, "主环境");
        assert_eq!(listed[0].updated_at, 1_700_000_000);

        let import_body = r#"{"session_id":"agent-old","node":"devbox"}"#;
        let imported: crate::events::ChatSession =
            json(post_body(&router, "/api/sessions/import", import_body).await).await;
        assert_eq!(imported.title, "节点旧会话");
        assert_eq!(imported.agent_session_id, "agent-old");
        assert_eq!(imported.status, crate::status::TASK_DONE);
        assert_eq!(imported.environment, "主环境");
        assert_eq!(imported.node, "devbox");
        assert_eq!(imported.work_dir, "/work/agent-old");

        let after: Vec<ImportableSession> =
            json(get_body(&router, "/api/sessions/importable").await).await;
        assert!(after.is_empty());
        let again: crate::events::ChatSession =
            json(post_body(&router, "/api/sessions/import", import_body).await).await;
        assert_eq!(again.id, imported.id);

        let missing = post_body(
            &router,
            "/api/sessions/import",
            r#"{"session_id":"missing","node":"devbox"}"#,
        )
        .await;
        assert_eq!(missing.status(), 400);
    }

    #[tokio::test]
    async fn node_event_reports_are_signed_and_need_a_linked_session() {
        let (_runtime, router) = app().await;
        let body = serde_json::json!({
            "node_name": "devbox",
            "session_id": "agent-s1",
            "events": [{"kind": "agent", "body": "hi"}]
        })
        .to_string();
        let unknown = signed_post(&router, "/api/nodes/events", &body, &other_key()).await;
        assert_eq!(unknown.status(), 400);
        let signed = signed_post(&router, "/api/nodes/events", &body, &key()).await;
        assert_eq!(signed.status(), 400);
    }

    #[tokio::test]
    async fn merge_and_cleanup_routes_report_missing_sessions() {
        let (_runtime, router) = app().await;
        let merge = post_body(&router, "/api/sessions/missing/merge", "{}").await;
        assert_eq!(merge.status(), 400);
        let cleanup = post_body(&router, "/api/sessions/missing/cleanup-worktree", "{}").await;
        assert_eq!(cleanup.status(), 400);
        let complete = post_body(&router, "/api/sessions/missing/complete", "{}").await;
        assert_eq!(complete.status(), 400);
        let sync = post_body(&router, "/api/sessions/missing/sync-branch", "{}").await;
        assert_eq!(sync.status(), 400);
        let handoff = post_body(
            &router,
            "/api/sessions/missing/handoff",
            r#"{"project_id":"","environment":"主环境","node":"devbox"}"#,
        )
        .await;
        assert_eq!(handoff.status(), 400);
    }

    #[tokio::test]
    async fn plan_reports_project_steps_and_keep_attempt_history() {
        let (runtime, router) = app().await;
        let key = key();
        join_node(&router, &runtime, &key).await;
        sqlx::query("INSERT INTO chat_sessions (id, title, node, agent_session_id, status, created_at, updated_at) VALUES ('c1', 't', 'devbox', 'agent-1', '在跑', 1, 1)")
            .execute(runtime.pool())
            .await
            .unwrap();
        let post_plan = |body: serde_json::Value| {
            let body = body.to_string();
            let router = router.clone();
            let key = key.clone();
            async move {
                signed_post(&router, protocol::NODE_PLAN_PATH, &body, &key)
                    .await
                    .status()
            }
        };
        assert_eq!(
            post_plan(serde_json::json!({
                "node_name": "devbox",
                "session_id": "agent-1",
                "fd_chat_session_id": "c1",
                "entries": [
                    {"content": "分析", "status": "in_progress", "priority": "high"},
                    {"content": "实现", "status": "pending"}
                ]
            }))
            .await,
            200
        );
        let steps: Vec<crate::events::SessionStep> =
            json(get_body(&router, "/api/sessions/c1/steps").await).await;
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].status, "in_progress");
        assert_eq!(steps[0].attempt, 1);
        assert!(steps[0].started_at.is_some());
        assert_eq!(steps[1].status, "pending");
        assert_eq!(steps[1].attempt, 0);
        assert!(steps[1].started_at.is_none());
        let session = crate::events::fetch_session(runtime.pool(), "c1")
            .await
            .unwrap();
        assert_eq!(session.fd_flow, "steps");
        assert_eq!(session.fd_step_current, "分析");
        assert_eq!(session.fd_step_done, 0);
        assert_eq!(session.fd_step_total, 2);

        // progress then reopen: history keeps the first completed range
        assert_eq!(
            post_plan(serde_json::json!({
                "node_name": "devbox",
                "session_id": "agent-1",
                "fd_chat_session_id": "c1",
                "entries": [
                    {"content": "分析", "status": "completed"},
                    {"content": "实现", "status": "in_progress"}
                ]
            }))
            .await,
            200
        );
        let steps: Vec<crate::events::SessionStep> =
            json(get_body(&router, "/api/sessions/c1/steps").await).await;
        assert_eq!(steps[0].status, "completed");
        assert!(steps[0].finished_at.is_some());
        assert_eq!(steps[1].attempt, 1);
        assert_eq!(
            post_plan(serde_json::json!({
                "node_name": "devbox",
                "session_id": "agent-1",
                "fd_chat_session_id": "c1",
                "entries": [
                    {"content": "分析", "status": "in_progress"},
                    {"content": "实现", "status": "pending"}
                ]
            }))
            .await,
            200
        );
        let steps: Vec<crate::events::SessionStep> =
            json(get_body(&router, "/api/sessions/c1/steps").await).await;
        assert_eq!(steps[0].attempt, 2);
        assert!(steps[0].finished_at.is_none());
        assert_eq!(
            steps[0]
                .fd_detail
                .get("history")
                .and_then(serde_json::Value::as_array)
                .map(Vec::len),
            Some(1)
        );
        // shrinking the plan removes trailing rows and direct completion fills started_at
        assert_eq!(
            post_plan(serde_json::json!({
                "node_name": "devbox",
                "session_id": "agent-1",
                "fd_chat_session_id": "c1",
                "entries": [{"content": "收尾", "status": "completed"}]
            }))
            .await,
            200
        );
        let steps: Vec<crate::events::SessionStep> =
            json(get_body(&router, "/api/sessions/c1/steps").await).await;
        assert_eq!(steps.len(), 1);
        assert!(steps[0].started_at.is_some());
        assert!(steps[0].finished_at.is_some());
        let session = crate::events::fetch_session(runtime.pool(), "c1")
            .await
            .unwrap();
        assert_eq!(session.fd_step_done, 1);
        assert_eq!(session.fd_step_total, 1);

        // event stream keeps one deduped fd.step event per distinct summary
        let events = runtime.session_events("c1").await.unwrap();
        let step_events: Vec<_> = events.iter().filter(|e| e.tool_name == "fd.step").collect();
        assert!(!step_events.is_empty());
        assert!(step_events.last().unwrap().body.contains("1/1 步完成"));
        assert_eq!(
            post_plan(serde_json::json!({
                "node_name": "devbox",
                "session_id": "agent-1",
                "fd_chat_session_id": "c1",
                "entries": [{"content": "收尾", "status": "completed"}]
            }))
            .await,
            200
        );
        let after = runtime.session_events("c1").await.unwrap();
        assert_eq!(after.len(), events.len());

        // unknown session and wrong signature are rejected
        assert_eq!(
            post_plan(serde_json::json!({
                "node_name": "devbox",
                "session_id": "missing",
                "fd_chat_session_id": "missing",
                "entries": []
            }))
            .await,
            400
        );
        let forged = signed_post(
            &router,
            protocol::NODE_PLAN_PATH,
            &serde_json::json!({
                "node_name": "devbox",
                "session_id": "agent-1",
                "fd_chat_session_id": "c1",
                "entries": []
            })
            .to_string(),
            &other_key(),
        )
        .await;
        assert_ne!(forged.status(), 200);
    }

    #[tokio::test]
    async fn permission_routes_require_signature_and_drive_session_state() {
        let (runtime, router) = app().await;
        let key = key();
        join_node(&router, &runtime, &key).await;
        runtime
            .report_agents(
                AgentReportRequest {
                    node_name: "devbox".to_string(),
                    agents: vec![acp::AgentProbe {
                        id: "opencode".to_string(),
                        name: "OpenCode".to_string(),
                        status: "能用".to_string(),
                        fd_node: "devbox".to_string(),
                        fd_reason: None,
                    }],
                },
                &key.fingerprint(),
            )
            .await
            .unwrap();
        sqlx::query("INSERT INTO settings (key, value) VALUES ('default_environment', '主环境')")
            .execute(runtime.pool())
            .await
            .unwrap();
        runtime
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                node: "devbox".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        let session = runtime.sessions(false).await.unwrap().pop().unwrap();
        assert_eq!(
            get_body(&router, &format!("/api/sessions/{}/permission", session.id))
                .await
                .status(),
            200
        );

        let report = serde_json::json!({
            "node_name": "devbox",
            "request": {
                "request_id": "r1",
                "title": "运行 cargo",
                "options": ["allow_once", "reject_once"],
                "fd_tool": "bash",
                "fd_session_id": session.id
            }
        })
        .to_string();
        assert_eq!(
            signed_post(&router, protocol::NODE_PERMISSION_PATH, &report, &key)
                .await
                .status(),
            200
        );
        // Stranger signature is rejected.
        assert_ne!(
            signed_post(
                &router,
                protocol::NODE_PERMISSION_PATH,
                &report,
                &other_key()
            )
            .await
            .status(),
            200
        );
        let pending: serde_json::Value =
            json(get_body(&router, &format!("/api/sessions/{}/permission", session.id)).await)
                .await;
        assert_eq!(pending["request_id"], "r1");
        assert_eq!(pending["status"], "待批准");

        let approved: serde_json::Value = json(
            post_body(
                &router,
                &format!("/api/sessions/{}/permission/decision", session.id),
                r#"{"decision":"approve_once"}"#,
            )
            .await,
        )
        .await;
        assert_eq!(approved["status"], "已批准");
        let bad = post_body(
            &router,
            &format!("/api/sessions/{}/permission/decision", session.id),
            r#"{"decision":"nope"}"#,
        )
        .await;
        assert_eq!(bad.status(), 400);

        assert_eq!(
            post_body(
                &router,
                &format!("/api/sessions/{}/bypass", session.id),
                r#"{"enabled":true}"#,
            )
            .await
            .status(),
            200
        );
        assert_eq!(
            post_body(&router, "/api/sessions/nope/bypass", r#"{"enabled":true}"#)
                .await
                .status(),
            400
        );
        assert_eq!(
            get_body(&router, "/api/sessions/nope/permission")
                .await
                .status(),
            400
        );
        assert_eq!(
            get_body(&router, &format!("/api/sessions/{}/events", session.id))
                .await
                .status(),
            200
        );
    }

    #[tokio::test]
    async fn session_switch_model_route_validates_and_queues() {
        let (runtime, router) = app().await;
        let key = key();
        join_node(&router, &runtime, &key).await;
        sqlx::query(
            "INSERT INTO providers (name, endpoint, default_model, models, credential_hint) VALUES ('openrouter', 'https://example.invalid', 'm1', '[\"m1\",\"m2\"]', '')",
        )
        .execute(runtime.pool())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO chat_sessions (id, title, message, environment, agent, model_provider, model, node, status, created_at, updated_at, fd_node_id) VALUES ('s1', 't', '', '主环境', 'opencode', 'openrouter', 'm1', 'devbox', '待验收', 1, 1, 'devbox')",
        )
        .execute(runtime.pool())
        .await
        .unwrap();
        let ok = post_body(
            &router,
            "/api/sessions/s1/switch-model",
            r#"{"model":"m2","provider":"openrouter"}"#,
        )
        .await;
        assert_eq!(ok.status(), 200);
        let switch_state: String =
            sqlx::query_scalar("SELECT fd_switch_state FROM chat_sessions WHERE id = 's1'")
                .fetch_one(runtime.pool())
                .await
                .unwrap();
        assert_eq!(switch_state, "切换模型");
        let busy = post_body(
            &router,
            "/api/sessions/s1/switch-model",
            r#"{"model":"m2"}"#,
        )
        .await;
        assert_eq!(busy.status(), 400);
        let missing = post_body(
            &router,
            "/api/sessions/nope/switch-model",
            r#"{"model":"m2"}"#,
        )
        .await;
        assert_eq!(missing.status(), 400);
    }

    #[tokio::test]
    async fn session_switch_agent_route_validates_and_queues() {
        let (runtime, router) = app().await;
        let key = key();
        join_node(&router, &runtime, &key).await;
        assert_eq!(
            signed_post(
                &router,
                "/api/nodes/agents",
                r#"{"node_name":"devbox","agents":[{"id":"amp","name":"Amp","status":"能用","fd_node":"devbox"}]}"#,
                &key
            )
            .await
            .status(),
            200
        );
        sqlx::query(
            "INSERT INTO chat_sessions (id, title, message, environment, agent, model_provider, model, node, status, created_at, updated_at, fd_node_id) VALUES ('s1', 't', '', '主环境', 'opencode', '', '', 'devbox', '待验收', 1, 1, 'devbox')",
        )
        .execute(runtime.pool())
        .await
        .unwrap();
        let ok = post_body(
            &router,
            "/api/sessions/s1/switch-agent",
            r#"{"agent":"amp","message":"继续"}"#,
        )
        .await;
        assert_eq!(ok.status(), 200);
        let switch_state: String =
            sqlx::query_scalar("SELECT fd_switch_state FROM chat_sessions WHERE id = 's1'")
                .fetch_one(runtime.pool())
                .await
                .unwrap();
        assert_eq!(switch_state, "切换 agent");
        let rejected = post_body(
            &router,
            "/api/sessions/s1/switch-agent",
            r#"{"agent":"amp"}"#,
        )
        .await;
        assert_eq!(rejected.status(), 400);
        let missing = post_body(
            &router,
            "/api/sessions/nope/switch-agent",
            r#"{"agent":"amp"}"#,
        )
        .await;
        assert_eq!(missing.status(), 400);
    }

    #[tokio::test]
    async fn tunnel_route_attaches_joined_node_and_rejects_unknown_keys() {
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;
        let (runtime, router) = app().await;
        let key = key();
        join_node(&router, &runtime, &key).await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        let mut request = format!("ws://{address}{}", protocol::NODE_TUNNEL_PATH)
            .as_str()
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert(NODE_KEY_HEADER, key.public_hex().parse().unwrap());
        request.headers_mut().insert(
            NODE_SIGNATURE_HEADER,
            key.sign(&protocol::signing_payload(
                "GET",
                protocol::NODE_TUNNEL_PATH,
                b"",
            ))
            .parse()
            .unwrap(),
        );
        let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
        for _ in 0..50 {
            if runtime.tunnels().has_tunnel("devbox").await {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(runtime.tunnels().has_tunnel("devbox").await);
        socket.close(None).await.unwrap();
        for _ in 0..50 {
            if !runtime.tunnels().has_tunnel("devbox").await {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(!runtime.tunnels().has_tunnel("devbox").await);

        // A joined key that is not registered cannot open a tunnel.
        let stranger = other_key();
        let mut request = format!("ws://{address}{}", protocol::NODE_TUNNEL_PATH)
            .as_str()
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert(NODE_KEY_HEADER, stranger.public_hex().parse().unwrap());
        request.headers_mut().insert(
            NODE_SIGNATURE_HEADER,
            stranger
                .sign(&protocol::signing_payload(
                    "GET",
                    protocol::NODE_TUNNEL_PATH,
                    b"",
                ))
                .parse()
                .unwrap(),
        );
        assert!(tokio_tungstenite::connect_async(request).await.is_err());
        server.abort();
    }

    async fn multipart_post(
        router: &Router,
        uri: &str,
        content_type: &str,
        body: String,
    ) -> axum::response::Response {
        router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(uri)
                    .header("content-type", content_type)
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    fn multipart_file(
        boundary: &str,
        field: &str,
        filename: &str,
        mime: &str,
        content: &str,
    ) -> String {
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{field}\"; filename=\"{filename}\"\r\nContent-Type: {mime}\r\n\r\n{content}\r\n--{boundary}--\r\n"
        )
    }

    #[tokio::test]
    async fn attachment_routes_parse_multipart_and_reject_bad_forms() {
        let pool = crate::db::open_in_memory().await.unwrap();
        sqlx::query("INSERT INTO chat_sessions (id, title, created_at, updated_at) VALUES ('s1', 't', 1, 1)")
            .execute(&pool)
            .await
            .unwrap();
        let root = crate::db::temp_dir("runtime-attachment-routes");
        let runtime = RuntimeState::from_pool(pool).with_attachments_dir(root.clone());
        let router = Router::new()
            .route("/api/attachments", post(upload_attachment))
            .route(
                "/api/sessions/:id/attachments",
                post(upload_session_attachment),
            )
            .with_state(runtime);

        let good = multipart_file("B", "file", "note.txt", "text/plain", "hello");
        let response = multipart_post(
            &router,
            "/api/attachments",
            "multipart/form-data; boundary=B",
            good,
        )
        .await;
        assert_eq!(response.status(), 200);
        let info: crate::attachments::AttachmentInfo = json(response).await;
        assert_eq!(info.name, "note.txt");
        assert_eq!(info.size, 5);
        assert!(root.join(&info.id).is_file());

        let bound = multipart_file("B", "file", "bound.txt", "text/plain", "abc");
        assert_eq!(
            multipart_post(
                &router,
                "/api/sessions/s1/attachments",
                "multipart/form-data; boundary=B",
                bound,
            )
            .await
            .status(),
            200
        );
        assert_eq!(
            multipart_post(
                &router,
                "/api/sessions/missing/attachments",
                "multipart/form-data; boundary=B",
                multipart_file("B", "file", "a.txt", "text/plain", "x"),
            )
            .await
            .status(),
            400
        );
        assert_eq!(
            multipart_post(
                &router,
                "/api/attachments",
                "multipart/form-data",
                "x".to_string()
            )
            .await
            .status(),
            400
        );
        assert_eq!(
            multipart_post(
                &router,
                "/api/attachments",
                "multipart/form-data; boundary=B",
                multipart_file("B", "other", "a.txt", "text/plain", "x"),
            )
            .await
            .status(),
            400
        );
        assert_eq!(
            multipart_post(
                &router,
                "/api/attachments",
                "multipart/form-data; boundary=B",
                "--B--\r\n".to_string(),
            )
            .await
            .status(),
            400
        );
        assert_eq!(
            multipart_post(
                &router,
                "/api/attachments",
                "multipart/form-data; boundary=B",
                "--B\r\nContent-Disposition: form-data".to_string(),
            )
            .await
            .status(),
            400
        );
        assert_eq!(
            multipart_post(
                &router,
                "/api/attachments",
                "multipart/form-data; boundary=B",
                "--B\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.txt\"\r\nContent-Type: text/plain\r\n\r\nhello".to_string(),
            )
            .await
            .status(),
            400
        );
        let _ = std::fs::remove_dir_all(root);
    }
}
