#[cfg(test)]
mod route_tests {
    use super::super::routes::*;
    use super::super::state::*;
    use crate::projects::{decide_task_handler, DecisionState, ProjectState};
    use axum::body::Body;
    use axum::http::Request;
    use axum::routing::{get, post};
    use axum::Router;
    use identity::KeyPair;
    use protocol::{NODE_KEY_HEADER, NODE_SIGNATURE_HEADER};
    use tower::ServiceExt;

    async fn app() -> (RuntimeState, Router) {
        let pool = crate::db::open_in_memory().await.unwrap();
        let runtime = RuntimeState::from_pool(pool.clone());
        sqlx::raw_sql(
            "INSERT INTO environments (name) VALUES ('主环境');
             INSERT INTO projects (name, environment, archived) VALUES ('Foundry Core', '主环境', 0);
             INSERT INTO project_tasks (id, project, title, status, meta, why, fd_step, fd_review, fd_bugs, fd_report, fd_git_ref, fd_events) VALUES ('#42', 'Foundry Core', '迁移脚本 schema 冲突', '等你决定', '迁移幂等；测试全绿', '残留 worktree', '步骤3 开发', '第1轮', '1（🔴 迁移幂等）', '.mdflow/milestones/v0.1.7-reports/round1/step4b-code-review.md', '77b78ad', '审批 · 等待决定');",
        )
        .execute(&pool)
        .await
        .unwrap();
        let projects = ProjectState::from_pool(pool);
        let decision_router = Router::new()
            .route(
                "/api/projects/:name/tasks/:id/decision",
                post(decide_task_handler),
            )
            .with_state(DecisionState { projects });
        let router = Router::new()
            .route("/api/nodes", get(nodes))
            .route("/api/nodes/join", post(join))
            .route("/api/nodes/heartbeat", post(heartbeat))
            .route("/api/nodes/agents", post(report_agents))
            .route("/api/nodes/sessions", post(report_sessions))
            .route("/api/nodes/registry", get(node_registry))
            .route("/api/nodes/registry/bins", get(node_manual_bins))
            .route("/api/nodes/tokens", get(list_tokens).post(create_token))
            .route("/api/nodes/tokens/revoke", post(revoke_token))
            .route("/api/registry", get(registry).post(set_registry))
            .route("/api/registry/scan", post(request_scan))
            .route("/api/registry/bin", post(add_manual_bin))
            .route("/api/registry/bins", get(manual_bins))
            .route("/api/sessions", get(sessions).post(create_session))
            .route("/api/sessions/resume", post(resume_session))
            .route("/api/notifications", get(notifications))
            .route("/api/notifications/read-all", post(read_all))
            .route("/api/audit", get(audit))
            .with_state(runtime.clone())
            .merge(decision_router);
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
        assert_eq!(
            post_body(
                &router,
                "/api/sessions",
                r#"{"title":"新会话","node_name":"devbox","agent":"opencode"}"#,
            )
            .await
            .status(),
            200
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
        assert_eq!(
            post_body(
                &router,
                "/api/registry",
                r#"[{"id":"a","name":"Amp","version":"1","description":"d","repository":"r","license":"Apache-2.0","icon":"A","distribution":"binary","authMethods":[]}]"#,
            )
            .await
            .status(),
            200
        );
        assert_eq!(get_body(&router, "/api/registry").await.status(), 200);
        let registry: Vec<acp::RegistryEntry> =
            json(signed_get(&router, "/api/nodes/registry", &key).await).await;
        assert_eq!(registry.len(), 1);
        assert_eq!(registry[0].id, "a");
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
            400
        );
        assert_eq!(get_body(&router, "/api/registry/bins").await.status(), 200);
        assert_eq!(get_body(&router, "/api/notifications").await.status(), 200);
        assert_eq!(
            post_body(&router, "/api/notifications/read-all", "")
                .await
                .status(),
            200
        );
        assert_eq!(get_body(&router, "/api/audit").await.status(), 200);
        assert_eq!(
            post_body(
                &router,
                "/api/projects/Foundry%20Core/tasks/%2342/decision",
                r#"{"decision":"审批","reason":"允许使用 staging-mysql"}"#,
            )
            .await
            .status(),
            200
        );
        assert_eq!(
            post_body(
                &router,
                "/api/projects/Foundry%20Core/tasks/%2342/decision",
                r#"{"decision":"未知","reason":""}"#,
            )
            .await
            .status(),
            400
        );
        assert_eq!(
            post_body(
                &router,
                "/api/projects/Foundry%20Core/tasks/%2342/decision",
                r#"{"reason":""}"#,
            )
            .await
            .status(),
            400
        );
    }

    #[tokio::test]
    async fn task_decision_writes_notification_and_audit() {
        let (_runtime, router) = app().await;
        let response = post_body(
            &router,
            "/api/projects/Foundry%20Core/tasks/%2342/decision",
            r#"{"decision":"拒绝","reason":"未授权访问敏感资源"}"#,
        )
        .await;
        assert_eq!(response.status(), 200);
        let notices: Vec<NotificationRecord> =
            json(get_body(&router, "/api/notifications").await).await;
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].kind, "拒绝");
        assert_eq!(notices[0].task_id, "#42");
        assert_eq!(notices[0].title, "任务 #42 拒绝");
        assert_eq!(notices[0].meta, "未授权访问敏感资源");
        let context = notices[0].context.as_ref().unwrap();
        assert_eq!(context.get("step").map(String::as_str), Some("步骤3 开发"));
        assert_eq!(context.get("review").map(String::as_str), Some("第1轮"));
        assert_eq!(
            context.get("bugs").map(String::as_str),
            Some("1（🔴 迁移幂等）")
        );
        assert_eq!(
            context.get("report").map(String::as_str),
            Some(".mdflow/milestones/v0.1.7-reports/round1/step4b-code-review.md")
        );
        assert_eq!(context.get("gitRef").map(String::as_str), Some("77b78ad"));
        let audit: Vec<AuditRecord> = json(get_body(&router, "/api/audit").await).await;
        assert_eq!(audit.len(), 1);
        assert_eq!(audit[0].object, "#42");
        assert_eq!(audit[0].action, "task/拒绝");
        assert_eq!(audit[0].source, "页面");
        assert_eq!(audit[0].result, "成功");
    }

    #[tokio::test]
    async fn task_decision_rejects_unknown_project() {
        let (_runtime, router) = app().await;
        let response = post_body(
            &router,
            "/api/projects/Missing/tasks/%2342/decision",
            r#"{"decision":"审批","reason":""}"#,
        )
        .await;
        assert_eq!(response.status(), 400);
    }

    #[tokio::test]
    async fn token_revoke_route_returns_bad_request_when_missing() {
        let (_runtime, router) = app().await;
        let response = post_body(&router, "/api/nodes/tokens/revoke", r#"{"id":999}"#).await;
        assert_eq!(response.status(), 400);
    }
}
