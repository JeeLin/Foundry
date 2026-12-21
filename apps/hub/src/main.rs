use axum::{routing::get, Router};
use include_dir::{include_dir, Dir};
use rusqlite::Connection;
use std::net::SocketAddr;
use tower_http::services::ServeDir;

const WEB_DIST: Dir = include_dir!("$FD_WEB_DIST");

fn health() -> &'static str {
    "ok"
}

fn open_database() -> Result<Connection, rusqlite::Error> {
    let conn = Connection::open_in_memory()?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "busy_timeout", "5000")?;
    Ok(conn)
}

async fn index_html() -> &'static str {
    WEB_DIST
        .get_file("index.html")
        .and_then(|file| file.contents_utf8())
        .unwrap_or("<!doctype html><title>Foundry</title>")
}

fn build_app() -> Router {
    let assets = ServeDir::new(env!("FD_WEB_DIST"));
    Router::new()
        .route("/health", get(health))
        .route("/", get(index_html))
        .fallback_service(assets)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let _conn = open_database()?;
    let app = build_app();
    let addr = SocketAddr::from(([127, 0, 0, 1], 8787));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    #[tokio::test]
    async fn health_route_returns_ok() {
        let response = build_app()
            .oneshot(Request::builder().uri("/health").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
    }

    #[tokio::test]
    async fn index_route_returns_embedded_html() {
        let response = build_app()
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
    }

    #[test]
    fn database_uses_wal_and_busy_timeout() {
        let conn = open_database().unwrap();
        let journal: String = conn.pragma_query_value(None, "journal_mode", |row| row.get(0)).unwrap();
        let timeout: i64 = conn.pragma_query_value(None, "busy_timeout", |row| row.get(0)).unwrap();
        assert_eq!(journal.to_lowercase(), "wal");
        assert_eq!(timeout, 5000);
    }
}
