#[cfg(test)]
mod route_tests {
    use super::super::routes::*;
    use super::super::state::*;
    use axum::body::Body;
    use axum::http::Request;
    use axum::routing::{get, post};
    use axum::Router;
    use tower::ServiceExt;

    fn app() -> (RuntimeState, Router) {
        let runtime = RuntimeState::new();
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
            .with_state(runtime.clone());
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
