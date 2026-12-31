//! Node projections: agent reports, node list, registry cache and scan epochs.
//! Split out of `state.rs` so each module owns one area.

use super::state::{
    online, NodeActivity, NodeActivityItem, NodeLogs, NodeProjection, RuntimeState,
    NODE_LOG_DEFAULT_LIMIT, NODE_LOG_MAX_LIMIT,
};
use crate::api::{AppError, OkResponse};
use crate::auth::unix_seconds;
use crate::history::{notify, record_audit};
use crate::status::{NODE_OFFLINE, NODE_ONLINE};
use acp::{AgentProbe, RegistryEntry, SessionSummary};
use protocol::{
    AgentReportRequest, SessionReportRequest, NOTICE_PROBE, PROBE_NOT_FOUND, PROBE_READY,
};
use sqlx::Row;

impl RuntimeState {
    pub async fn report_agents(
        &self,
        request: AgentReportRequest,
        fingerprint: &str,
    ) -> Result<OkResponse, AppError> {
        let mut tx = self.verified_tx(fingerprint, &request.node_name).await?;
        // `agents` is NOT NULL, and verified_tx just proved the row exists, so
        // reading it always yields the stored list.
        let previous: String =
            sqlx::query_scalar("SELECT agents FROM nodes WHERE fingerprint = ?1")
                .bind(fingerprint)
                .fetch_one(&mut *tx)
                .await?;
        let previous: Vec<AgentProbe> =
            serde_json::from_str(&previous).map_err(crate::api::internal_error)?;
        let body = serde_json::to_string(&request.agents).map_err(crate::api::internal_error)?;
        sqlx::query("UPDATE nodes SET agents = ?1 WHERE fingerprint = ?2")
            .bind(body)
            .bind(fingerprint)
            .execute(&mut *tx)
            .await?;
        let mut fresh_failures = Vec::new();
        for agent in request
            .agents
            .iter()
            .filter(|agent| agent.status != PROBE_READY)
        {
            let unchanged = previous
                .iter()
                .any(|old| old.id == agent.id && old.status == agent.status);
            if !unchanged {
                fresh_failures.push(agent.clone());
            }
        }
        for agent in fresh_failures {
            // "没找到" is a legitimate probe verdict, not a failure, so the
            // notice carries the verdict itself instead of borrowing a kind
            // that the failure filter would fold in.
            notify(
                &mut tx,
                NOTICE_PROBE,
                &format!("Agent {} {}", agent.name, agent.status),
                &format!("{} · {}", request.node_name, agent.fd_node),
                "",
                None,
            )
            .await?;
            if agent.status != PROBE_NOT_FOUND {
                record_audit(
                    &mut tx,
                    &agent.name,
                    "ACP initialize",
                    "node",
                    &agent.status,
                    agent.fd_reason.as_deref().unwrap_or(""),
                )
                .await?;
            }
        }
        tx.commit().await?;
        Ok(OkResponse { ok: true })
    }

    pub async fn report_sessions(
        &self,
        request: SessionReportRequest,
        fingerprint: &str,
    ) -> Result<OkResponse, AppError> {
        let mut tx = self.verified_tx(fingerprint, &request.node_name).await?;
        // Older nodes do not stamp a session time; the report itself is the
        // moment the node saw these sessions, so the 更新 column stays useful.
        let now = unix_seconds();
        let sessions: Vec<SessionSummary> = request
            .sessions
            .into_iter()
            .map(|mut session| {
                session.fd_updated_at = session.fd_updated_at.or(Some(now));
                session
            })
            .collect();
        let body = serde_json::to_string(&sessions).map_err(crate::api::internal_error)?;
        sqlx::query("UPDATE nodes SET sessions = ?1 WHERE fingerprint = ?2")
            .bind(body)
            .bind(fingerprint)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(OkResponse { ok: true })
    }

    pub async fn nodes(&self) -> Result<Vec<NodeProjection>, AppError> {
        let rows = sqlx::query(
            "SELECT n.name, n.fingerprint, n.environment, n.last_seen, n.agents, n.tags, c.id, c.title, n.os, n.arch, n.hostname, n.version FROM nodes n LEFT JOIN chat_sessions c ON c.id = (SELECT id FROM chat_sessions WHERE node = n.name AND status = ?1 ORDER BY updated_at DESC, id DESC LIMIT 1) ORDER BY n.name",
        )
        .bind(crate::status::TASK_RUNNING)
        .fetch_all(&self.pool)
        .await?;
        let now = unix_seconds() as u64;
        let mut projections = Vec::new();
        for row in rows {
            let agents: Vec<AgentProbe> = serde_json::from_str(&row.get::<String, _>(4))
                .map_err(crate::api::internal_error)?;
            let tags: Vec<String> = serde_json::from_str(&row.get::<String, _>(5))
                .map_err(crate::api::internal_error)?;
            let running: Option<(String, String)> = row
                .get::<Option<String>, _>(6)
                .map(|id| (id, row.get::<Option<String>, _>(7).unwrap_or_default()));
            let current = match running {
                Some((id, title)) => {
                    let short: String = id.chars().take(4).collect();
                    format!("#{short} {title}")
                }
                None => String::new(),
            };
            let last_seen = row.get::<i64, _>(3) as u64;
            projections.push(NodeProjection {
                name: row.get(0),
                fingerprint: row.get(1),
                environment: row.get(2),
                status: if online(last_seen, now) {
                    NODE_ONLINE.to_string()
                } else {
                    NODE_OFFLINE.to_string()
                },
                last_seen,
                agents,
                tags,
                current,
                os: row.get(8),
                arch: row.get(9),
                hostname: row.get(10),
                version: row.get(11),
            });
        }
        Ok(projections)
    }

    pub async fn node_logs(
        &self,
        name: &str,
        offset: usize,
        limit: usize,
    ) -> Result<NodeLogs, AppError> {
        let limit = if limit == 0 {
            NODE_LOG_DEFAULT_LIMIT
        } else {
            limit.min(NODE_LOG_MAX_LIMIT)
        };
        let log_tail: Option<String> =
            sqlx::query_scalar("SELECT log_tail FROM nodes WHERE name = ?1")
                .bind(name)
                .fetch_optional(&self.pool)
                .await?;
        let Some(log_tail) = log_tail else {
            return Err(AppError::InvalidRequest("node not found".to_string()));
        };
        let all: Vec<String> = log_tail.lines().map(str::to_string).collect();
        let total = all.len();
        let end = total.saturating_sub(offset);
        let start = end.saturating_sub(limit);
        let lines = all
            .get(start..end)
            .map(<[String]>::to_vec)
            .unwrap_or_default();
        Ok(NodeLogs {
            node: name.to_string(),
            lines,
            total,
            offset,
            limit,
            has_more: start > 0,
        })
    }

    pub async fn node_activity(&self, name: &str) -> Result<NodeActivity, AppError> {
        let exists: Option<i64> = sqlx::query_scalar("SELECT 1 FROM nodes WHERE name = ?1")
            .bind(name)
            .fetch_optional(&self.pool)
            .await?;
        if exists.is_none() {
            return Err(AppError::InvalidRequest("node not found".to_string()));
        }
        let rows: Vec<(i64, String, String, String, i64, i64)> = sqlx::query_as(
            "SELECT id, kind, status, result, created_at, updated_at FROM node_commands WHERE node_name = ?1 ORDER BY id DESC LIMIT 200",
        )
        .bind(name)
        .fetch_all(&self.pool)
        .await?;
        Ok(NodeActivity {
            node: name.to_string(),
            items: rows
                .into_iter()
                .map(
                    |(id, kind, status, result, created_at, updated_at)| NodeActivityItem {
                        id,
                        kind,
                        status,
                        result,
                        created_at,
                        updated_at,
                    },
                )
                .collect(),
        })
    }

    pub async fn registry(&self) -> Result<Vec<RegistryEntry>, AppError> {
        let bodies: Vec<String> =
            sqlx::query_scalar("SELECT body FROM registry_entries ORDER BY position")
                .fetch_all(&self.pool)
                .await?;
        let mut entries = Vec::new();
        for body in bodies {
            entries.push(serde_json::from_str(&body).map_err(crate::api::internal_error)?);
        }
        Ok(entries)
    }

    /// Pulls the published metadata and replaces the local cache only when the
    /// fetch and projection both succeed; a failure leaves the old cache intact.
    pub async fn refresh_registry(&self) -> Result<usize, AppError> {
        let entries =
            crate::registry::fetch_entries(&self.registry_client, &self.registry_url).await?;
        let count = entries.len();
        self.set_registry(entries).await?;
        Ok(count)
    }

    pub async fn set_registry(&self, entries: Vec<RegistryEntry>) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM registry_entries")
            .execute(&mut *tx)
            .await?;
        for (position, entry) in entries.iter().enumerate() {
            let body = serde_json::to_string(entry).map_err(crate::api::internal_error)?;
            sqlx::query("INSERT INTO registry_entries (position, body) VALUES (?1, ?2)")
                .bind(position as i64)
                .bind(body)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// The bin path lives on the node's machine, not the Hub's, so it cannot
    /// be checked here. Adding one bumps the scan epoch so the node immediately
    /// probes it, matching the "添加并扫描" button.
    pub async fn add_manual_bin(&self, bin: String) -> Result<OkResponse, AppError> {
        if bin.trim().is_empty() {
            return Err(AppError::InvalidRequest("bin is required".to_string()));
        }
        sqlx::query("INSERT OR IGNORE INTO manual_bins (bin) VALUES (?1)")
            .bind(bin.trim())
            .execute(&self.pool)
            .await?;
        self.request_scan().await?;
        Ok(OkResponse { ok: true })
    }

    pub async fn manual_bins(&self) -> Result<Vec<String>, AppError> {
        let bins = sqlx::query_scalar("SELECT bin FROM manual_bins ORDER BY bin")
            .fetch_all(&self.pool)
            .await?;
        Ok(bins)
    }

    pub async fn request_scan(&self) -> Result<u64, AppError> {
        let value: i64 = sqlx::query_scalar(
            "UPDATE runtime_meta SET value = value + 1 WHERE key = 'scan_epoch' RETURNING value",
        )
        .fetch_one(&self.pool)
        .await?;
        Ok(value as u64)
    }
}
