#[cfg(test)]
mod route_tests {
    use super::super::routes::*;
    use super::super::state::*;
    use crate::projects::ProjectState;
    use axum::body::Body;
    use axum::http::Request;
    use axum::routing::{get, post};
    use axum::Router;
    use tower::ServiceExt;

    fn app() -> (RuntimeState, Router) {
        let runtime = RuntimeState::new();
        let projects =
            ProjectState::from_connection(rusqlite::Connection::open_in_memory().unwrap()).unwrap();
        let decision_router = Router::new()
            .route("/api/tasks/:id/decision", post(decide_task))
            .with_state(DecisionState {
                runtime: runtime.clone(),
                projects,
            });
        let router = Router::new()
            .route("/api/nodes", get(nodes))
            .route("/api/nodes/join", post(join))
            .route("/api/nodes/heartbeat", post(heartbeat))
            .route("/api/nodes/agents", post(report_agents))
            .route("/api/nodes/sessions", post(report_sessions))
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

    async fn get_body(router: &Router, uri: &str) -> axum::response::Response {
        router
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn node_routes_cover_join_and_projection() {
        let (_runtime, router) = app();
        let response = post_body(&router, "/api/nodes/tokens", "").await;
        assert_eq!(response.status(), 200);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let token: AdmissionToken = serde_json::from_slice(&body).unwrap();
        let response = get_body(&router, &format!("/api/nodes/tokens?token={}", token.token)).await;
        assert_eq!(response.status(), 200);

        let join = format!(
            r#"{{"token":"{}","node_name":"devbox","fingerprint":"fp"}}"#,
            token.token
        );
        assert_eq!(
            post_body(&router, "/api/nodes/join", &join).await.status(),
            200
        );
        assert_eq!(
            post_body(&router, "/api/nodes/join", &join).await.status(),
            400
        );
        let response = get_body(&router, "/api/nodes").await;
        assert_eq!(response.status(), 200);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let nodes: Vec<NodeProjection> = serde_json::from_slice(&body).unwrap();
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].name, "devbox");
    }

    #[tokio::test]
    async fn runtime_routes_cover_registry_sessions_and_events() {
        let (runtime, router) = app();
        let token = runtime.create_token().unwrap();
        assert_eq!(
            post_body(
                &router,
                "/api/nodes/join",
                &format!(
                    r#"{{"token":"{}","node_name":"devbox","fingerprint":"fp"}}"#,
                    token
                ),
            )
            .await
            .status(),
            200
        );
        assert_eq!(
            post_body(
                &router,
                "/api/nodes/heartbeat",
                r#"{"node_name":"devbox","fingerprint":"fp","last_scan_epoch":0}"#,
            )
            .await
            .status(),
            200
        );
        assert_eq!(
            post_body(
                &router,
                "/api/nodes/agents",
                r#"{"node_name":"devbox","fingerprint":"fp","agents":[{"id":"a","name":"Amp","status":"能用","fd_node":"devbox"}]}"#,
            )
            .await
            .status(),
            200
        );
        assert_eq!(
            post_body(
                &router,
                "/api/nodes/sessions",
                r#"{"node_name":"devbox","fingerprint":"fp","sessions":[{"id":"s1","title":"会话","cwd":"/tmp"}]}"#,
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
                "/api/tasks/%2342/decision",
                r#"{"decision":"审批","reason":"允许使用 staging-mysql"}"#,
            )
            .await
            .status(),
            200
        );
        assert_eq!(
            post_body(
                &router,
                "/api/tasks/%2342/decision",
                r#"{"decision":"未知","reason":""}"#,
            )
            .await
            .status(),
            400
        );
        assert_eq!(
            post_body(&router, "/api/tasks/%2342/decision", r#"{"reason":""}"#,)
                .await
                .status(),
            400
        );
    }

    #[tokio::test]
    async fn task_decision_writes_notification_and_audit() {
        let (runtime, router) = app();
        let response = post_body(
            &router,
            "/api/tasks/%2342/decision",
            r#"{"decision":"拒绝","reason":"未授权访问敏感资源"}"#,
        )
        .await;
        assert_eq!(response.status(), 200);
        let notices = runtime.notifications().unwrap();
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
        let audit = runtime.audit().unwrap();
        assert_eq!(audit.len(), 1);
        assert_eq!(audit[0].object, "#42");
        assert_eq!(audit[0].action, "task/拒绝");
        assert_eq!(audit[0].source, "页面");
        assert_eq!(audit[0].result, "成功");
    }

    #[tokio::test]
    async fn token_revoke_route_returns_bad_request_when_missing() {
        let (_runtime, router) = app();
        let response = post_body(
            &router,
            "/api/nodes/tokens/revoke",
            r#"{"token":"missing"}"#,
        )
        .await;
        assert_eq!(response.status(), 400);
    }
}
