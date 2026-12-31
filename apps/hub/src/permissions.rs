use crate::api::AppError;
use crate::auth::unix_seconds;
use crate::commands::enqueue_command;
use crate::history::record_audit;
use crate::status::{OUTCOME_OK, TASK_RUNNING};
use protocol::{
    PermissionDecisionCommand, PermissionRequest, COMMAND_PERMISSION_DECISION,
    DECISION_ALLOW_SESSION, DECISION_APPROVE_ONCE, DECISION_DENY,
};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqliteConnection, SqlitePool};

pub const PENDING: &str = "待批准";
pub const APPROVED: &str = "已批准";
pub const ALLOWED_SESSION: &str = "本会话允许此类";
pub const REJECTED: &str = "已拒绝";
pub const AUTO_ALLOWED: &str = "自动放行";
pub const SESSION_PENDING_DECISION: &str = "等你决定";
pub const AUTO_DECISION: &str = "auto_allow";

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct PermissionView {
    pub request_id: String,
    pub session_id: String,
    pub title: String,
    pub tool_name: String,
    pub options: Vec<String>,
    pub status: String,
    pub decision: String,
    pub auto: bool,
}

fn parse_options(raw: &str) -> Result<Vec<String>, AppError> {
    serde_json::from_str(raw).map_err(crate::api::internal_error)
}

fn parse_decision(word: &str) -> Result<&'static str, AppError> {
    match word {
        DECISION_APPROVE_ONCE => Ok(DECISION_APPROVE_ONCE),
        DECISION_ALLOW_SESSION => Ok(DECISION_ALLOW_SESSION),
        DECISION_DENY => Ok(DECISION_DENY),
        other => Err(AppError::InvalidRequest(format!("未知权限决策：{other}"))),
    }
}

fn decision_label(decision: &str) -> &'static str {
    match decision {
        DECISION_APPROVE_ONCE => APPROVED,
        DECISION_ALLOW_SESSION => ALLOWED_SESSION,
        _ => REJECTED,
    }
}

async fn insert_event(
    tx: &mut SqliteConnection,
    session_id: &str,
    body: &str,
) -> Result<(), AppError> {
    crate::events::insert_event(tx, session_id, "warn", body).await?;
    Ok(())
}

async fn enqueue_decision(
    tx: &mut SqliteConnection,
    node_name: &str,
    session_id: &str,
    request_id: &str,
    decision: &str,
) -> Result<(), AppError> {
    let command = PermissionDecisionCommand {
        request_id: request_id.to_string(),
        decision: decision.to_string(),
        fd_session_id: session_id.to_string(),
    };
    let payload = serde_json::to_string(&command).map_err(crate::api::internal_error)?;
    enqueue_command(tx, node_name, COMMAND_PERMISSION_DECISION, &payload, None).await
}

async fn finish_request(
    tx: &mut SqliteConnection,
    node_name: &str,
    row: &sqlx::sqlite::SqliteRow,
    status: &str,
    decision: &str,
    wire_decision: &str,
) -> Result<PermissionView, AppError> {
    let request_id: String = row.get(0);
    let session_id: String = row.get(1);
    let title: String = row.get(2);
    let now = unix_seconds();
    sqlx::query(
        "UPDATE permission_requests SET status = ?1, decision = ?2, updated_at = ?3 WHERE request_id = ?4 AND node_name = ?5",
    )
    .bind(status)
    .bind(decision)
    .bind(now)
    .bind(&request_id)
    .bind(node_name)
    .execute(&mut *tx)
    .await?;
    enqueue_decision(tx, node_name, &session_id, &request_id, wire_decision).await?;
    insert_event(tx, &session_id, &format!("{status}：{title}")).await?;
    sqlx::query(
        "UPDATE chat_sessions SET status = ?1, updated_at = ?2 WHERE id = ?3 AND status = ?4",
    )
    .bind(TASK_RUNNING)
    .bind(now)
    .bind(&session_id)
    .bind(SESSION_PENDING_DECISION)
    .execute(&mut *tx)
    .await?;
    tracing::info!(session = %session_id, status = TASK_RUNNING, "session status changed");
    Ok(PermissionView {
        request_id,
        session_id,
        title: title.clone(),
        tool_name: row.get(3),
        options: parse_options(&row.get::<String, _>(5))?,
        status: status.to_string(),
        decision: decision.to_string(),
        auto: decision == AUTO_DECISION,
    })
}

async fn pending_row(
    tx: &mut SqliteConnection,
    session_id: &str,
    request_id: &str,
) -> Result<Option<sqlx::sqlite::SqliteRow>, AppError> {
    let sql = if request_id.trim().is_empty() {
        format!("SELECT request_id, session_id, title, tool_name, status, options, node_name FROM permission_requests WHERE session_id = ?1 AND status = '{PENDING}' ORDER BY updated_at DESC, request_id DESC LIMIT 1")
    } else {
        format!("SELECT request_id, session_id, title, tool_name, status, options, node_name FROM permission_requests WHERE session_id = ?1 AND request_id = ?2 AND status = '{PENDING}' LIMIT 1")
    };
    let mut query = sqlx::query(&sql).bind(session_id);
    if !request_id.trim().is_empty() {
        query = query.bind(request_id.trim());
    }
    Ok(query.fetch_optional(&mut *tx).await?)
}

/// Records a permission request reported by a node. When the session has
/// bypass enabled (or already allowed this tool for the session), the Hub
/// immediately answers allow and logs 自动放行.
pub(crate) async fn record_request(
    pool: &SqlitePool,
    node_name: &str,
    request: &PermissionRequest,
) -> Result<PermissionView, AppError> {
    let mut tx = pool.begin().await?;
    let session: Option<(String, bool)> = sqlx::query_as(
        "SELECT id, bypass FROM chat_sessions WHERE id = ?1 OR agent_session_id = ?1 ORDER BY (id = ?1) DESC LIMIT 1",
    )
    .bind(&request.fd_session_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((session_id, bypass)) = session else {
        return Err(AppError::InvalidRequest(
            "permission session not found".to_string(),
        ));
    };
    let options_json =
        serde_json::to_string(&request.options).map_err(crate::api::internal_error)?;
    let now = unix_seconds();
    sqlx::query(
        "INSERT INTO permission_requests (request_id, node_name, session_id, title, tool_name, options, status, decision, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, '', ?8, ?8) ON CONFLICT(node_name, request_id) DO UPDATE SET title = excluded.title, tool_name = excluded.tool_name, options = excluded.options",
    )
    .bind(&request.request_id)
    .bind(node_name)
    .bind(&session_id)
    .bind(&request.title)
    .bind(&request.fd_tool)
    .bind(&options_json)
    .bind(PENDING)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    let session_allowed: Option<String> = sqlx::query_scalar(
        "SELECT decision FROM permission_requests WHERE session_id = ?1 AND tool_name = ?2 AND (decision = ?3 OR decision = ?5) AND status NOT IN (?4, ?6) LIMIT 1",
    )
    .bind(&session_id)
    .bind(&request.fd_tool)
    .bind(DECISION_ALLOW_SESSION)
    .bind(PENDING)
    .bind(AUTO_DECISION)
    .bind(REJECTED)
    .fetch_optional(&mut *tx)
    .await?;
    let auto_by_session = session_allowed.is_some() && !bypass;
    let row = pending_row(&mut tx, &session_id, &request.request_id)
        .await?
        .ok_or(AppError::InvalidRequest(
            "permission request missing".to_string(),
        ))?;
    let view = if bypass || auto_by_session {
        let view = finish_request(
            &mut tx,
            node_name,
            &row,
            AUTO_ALLOWED,
            AUTO_DECISION,
            DECISION_ALLOW_SESSION,
        )
        .await?;
        record_audit(
            &mut tx,
            &session_id,
            "自动放行",
            "Hub",
            OUTCOME_OK,
            &format!("工具={}", row.get::<String, _>(3)),
        )
        .await?;
        view
    } else {
        sqlx::query("UPDATE chat_sessions SET status = ?1, updated_at = ?2 WHERE id = ?3")
            .bind(SESSION_PENDING_DECISION)
            .bind(now)
            .bind(&session_id)
            .execute(&mut *tx)
            .await?;
        tracing::info!(session = %session_id, status = SESSION_PENDING_DECISION, "session status changed");
        record_audit(
            &mut tx,
            &session_id,
            "权限请求",
            node_name,
            OUTCOME_OK,
            &format!("工具={}", row.get::<String, _>(3)),
        )
        .await?;
        PermissionView {
            request_id: row.get(0),
            session_id: row.get(1),
            title: row.get(2),
            tool_name: row.get(3),
            options: parse_options(&row.get::<String, _>(5))?,
            status: PENDING.to_string(),
            decision: String::new(),
            auto: false,
        }
    };
    tx.commit().await?;
    Ok(view)
}

/// Answers a pending permission request from the web page.
pub(crate) async fn decide(
    pool: &SqlitePool,
    session_id: &str,
    request_id: &str,
    decision: &str,
) -> Result<PermissionView, AppError> {
    let decision = parse_decision(decision)?;
    let mut tx = pool.begin().await?;
    let row = pending_row(&mut tx, session_id, request_id)
        .await?
        .ok_or(AppError::InvalidRequest("没有待批准的权限请求".to_string()))?;
    let node_name: String = row.get(6);
    let status = decision_label(decision);
    let view = finish_request(&mut tx, &node_name, &row, status, decision, decision).await?;
    record_audit(
        &mut tx,
        session_id,
        status,
        "页面",
        OUTCOME_OK,
        &format!("工具={} 决定={}", row.get::<String, _>(3), decision),
    )
    .await?;
    tx.commit().await?;
    Ok(view)
}

/// Toggles the session bypass switch. Enabling it also releases any requests
/// that are currently waiting on the user.
pub(crate) async fn set_bypass(
    pool: &SqlitePool,
    session_id: &str,
    enabled: bool,
) -> Result<(), AppError> {
    let mut tx = pool.begin().await?;
    let updated =
        sqlx::query("UPDATE chat_sessions SET bypass = ?1, updated_at = ?2 WHERE id = ?3")
            .bind(enabled)
            .bind(unix_seconds())
            .bind(session_id)
            .execute(&mut *tx)
            .await?;
    if updated.rows_affected() == 0 {
        return Err(AppError::InvalidRequest("会话不存在".to_string()));
    }
    let body = if enabled {
        "已开启 bypass：权限自动放行"
    } else {
        "已关闭 bypass：恢复需要批准"
    };
    insert_event(&mut tx, session_id, body).await?;
    record_audit(
        &mut tx,
        session_id,
        if enabled {
            "bypass 开启"
        } else {
            "bypass 关闭"
        },
        "页面",
        OUTCOME_OK,
        if enabled {
            "权限自动放行"
        } else {
            "恢复人工批准"
        },
    )
    .await?;
    if enabled {
        let rows = sqlx::query(
            "SELECT request_id, session_id, title, tool_name, status, options, node_name FROM permission_requests WHERE session_id = ?1 AND status = ?2 ORDER BY updated_at, request_id",
        )
        .bind(session_id)
        .bind(PENDING)
        .fetch_all(&mut *tx)
        .await?;
        for row in &rows {
            finish_request(
                &mut tx,
                row.get(6),
                row,
                AUTO_ALLOWED,
                AUTO_DECISION,
                DECISION_ALLOW_SESSION,
            )
            .await?;
        }
        sqlx::query("UPDATE chat_sessions SET status = ?1 WHERE id = ?2 AND status = ?3")
            .bind(TASK_RUNNING)
            .bind(session_id)
            .bind(SESSION_PENDING_DECISION)
            .execute(&mut *tx)
            .await?;
        tracing::info!(session = %session_id, status = TASK_RUNNING, "session status changed");
    }
    tx.commit().await?;
    Ok(())
}

/// Returns the latest pending permission request for a session, if any.
pub(crate) async fn current(
    pool: &SqlitePool,
    session_id: &str,
) -> Result<Option<PermissionView>, AppError> {
    let mut connection = pool.acquire().await?;
    let row = sqlx::query(
        "SELECT request_id, session_id, title, tool_name, status, options, node_name FROM permission_requests WHERE session_id = ?1 AND status = ?2 ORDER BY updated_at DESC, request_id DESC LIMIT 1",
    )
    .bind(session_id)
    .bind(PENDING)
    .fetch_optional(&mut *connection)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    Ok(Some(PermissionView {
        request_id: row.get(0),
        session_id: row.get(1),
        title: row.get(2),
        tool_name: row.get(3),
        options: parse_options(&row.get::<String, _>(5))?,
        status: row.get(4),
        decision: String::new(),
        auto: false,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::Row;

    async fn pool_with_session(bypass: bool) -> SqlitePool {
        let pool = crate::db::open_in_memory().await.unwrap();
        sqlx::query("INSERT INTO chat_sessions (id, title, environment, agent, node, agent_session_id, bypass, status, created_at, updated_at) VALUES ('cs1', 't', '主环境', 'opencode', 'devbox', 'as1', ?1, '在跑', 1, 1)")
            .bind(bypass)
            .execute(&pool)
            .await
            .unwrap();
        pool
    }

    fn req(id: &str, tool: &str) -> PermissionRequest {
        PermissionRequest {
            request_id: id.to_string(),
            title: format!("运行 {tool}"),
            options: vec!["allow_once".to_string(), "reject_once".to_string()],
            fd_tool: tool.to_string(),
            fd_session_id: "cs1".to_string(),
        }
    }

    async fn status_of(pool: &SqlitePool) -> (String, bool) {
        let row = sqlx::query("SELECT status, bypass FROM chat_sessions WHERE id = 'cs1'")
            .fetch_one(pool)
            .await
            .unwrap();
        (row.get(0), row.get(1))
    }

    async fn last_command(pool: &SqlitePool) -> (String, serde_json::Value) {
        let row: (String, String) =
            sqlx::query_as("SELECT kind, payload FROM node_commands ORDER BY id DESC LIMIT 1")
                .fetch_one(pool)
                .await
                .unwrap();
        (row.0, serde_json::from_str(&row.1).unwrap())
    }

    #[tokio::test]
    async fn pending_decisions_and_session_rules_flow() {
        let pool = pool_with_session(false).await;
        let mut missing = req("rx", "bash");
        missing.fd_session_id = "missing".to_string();
        assert!(record_request(&pool, "devbox", &missing).await.is_err());

        let first = record_request(&pool, "devbox", &req("r1", "bash"))
            .await
            .unwrap();
        assert_eq!(first.status, PENDING);
        assert!(!first.auto);
        assert_eq!(status_of(&pool).await.0, SESSION_PENDING_DECISION);
        assert!(current(&pool, "cs1").await.unwrap().is_some());
        assert!(current(&pool, "other").await.unwrap().is_none());

        let decided = decide(&pool, "cs1", "", DECISION_ALLOW_SESSION)
            .await
            .unwrap();
        assert_eq!(decided.status, ALLOWED_SESSION);
        assert_eq!(status_of(&pool).await.0, TASK_RUNNING);
        let (kind, payload) = last_command(&pool).await;
        assert_eq!(kind, COMMAND_PERMISSION_DECISION);
        assert_eq!(payload["decision"], DECISION_ALLOW_SESSION);

        // Same tool is auto-allowed by the session rule (non-bypass branch).
        let auto = record_request(&pool, "devbox", &req("r2", "bash"))
            .await
            .unwrap();
        assert_eq!(auto.status, AUTO_ALLOWED);
        assert!(auto.auto);
        let (_, payload) = last_command(&pool).await;
        assert_eq!(payload["decision"], DECISION_ALLOW_SESSION);

        // A different tool still asks, and deny rejects it by explicit id.
        let r3 = record_request(&pool, "devbox", &req("r3", "write"))
            .await
            .unwrap();
        assert_eq!(r3.status, PENDING);
        let denied = decide(&pool, "cs1", "r3", DECISION_DENY).await.unwrap();
        assert_eq!(denied.status, REJECTED);
        let (_, payload) = last_command(&pool).await;
        assert_eq!(payload["decision"], DECISION_DENY);
        assert!(decide(&pool, "cs1", "r3", DECISION_DENY).await.is_err());
        assert!(decide(&pool, "cs1", "r3", "bogus").await.is_err());

        let r4 = record_request(&pool, "devbox", &req("r4", "write"))
            .await
            .unwrap();
        assert_eq!(r4.status, PENDING);
        let approved = decide(&pool, "cs1", "r4", DECISION_APPROVE_ONCE)
            .await
            .unwrap();
        assert_eq!(approved.status, APPROVED);
        let (_, payload) = last_command(&pool).await;
        assert_eq!(payload["decision"], DECISION_APPROVE_ONCE);
    }

    #[tokio::test]
    async fn bypass_and_malformed_rows() {
        let pool = pool_with_session(true).await;
        let auto = record_request(&pool, "devbox", &req("b1", "bash"))
            .await
            .unwrap();
        assert_eq!(auto.status, AUTO_ALLOWED);
        assert_eq!(auto.decision, AUTO_DECISION);
        assert_eq!(status_of(&pool).await.0, TASK_RUNNING);

        // Turning bypass off asks normally, turning it back on releases pending.
        set_bypass(&pool, "cs1", false).await.unwrap();
        assert!(!status_of(&pool).await.1);
        let pending = record_request(&pool, "devbox", &req("b2", "shell"))
            .await
            .unwrap();
        assert_eq!(pending.status, PENDING);
        assert_eq!(status_of(&pool).await.0, SESSION_PENDING_DECISION);
        set_bypass(&pool, "cs1", true).await.unwrap();
        assert_eq!(status_of(&pool).await, (TASK_RUNNING.to_string(), true));
        assert!(current(&pool, "cs1").await.unwrap().is_none());
        assert!(set_bypass(&pool, "nope", true).await.is_err());

        sqlx::query("INSERT INTO permission_requests (request_id, node_name, session_id, title, tool_name, options, status, created_at, updated_at) VALUES ('bad', 'devbox', 'cs1', 't', 'bash', 'not-json', '待批准', 1, 1)")
            .execute(&pool)
            .await
            .unwrap();
        assert!(current(&pool, "cs1").await.is_err());
        assert!(decide(&pool, "cs1", "", DECISION_DENY).await.is_err());
        let pool2 = pool_with_session(false).await;
        set_bypass(&pool2, "cs1", true).await.unwrap();
        assert!(set_bypass(&pool2, "cs1", false).await.is_ok());
    }
}
