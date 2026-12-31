//! Session lifecycle: options, creation, import, resume, events, permissions
//! and notifications. Split out of `state.rs` so each module owns one area.

use super::state::{
    AuditRecord, AuditRow, CleanupRequest, CreatedSession, HandoffRequest, ImportSessionRequest,
    ImportableSession, MergeRequest, NodeProjection, NotificationRecord, NotificationRow,
    RuntimeState, SessionCreateRequest, SessionOptions, SessionResumeRequest, SwitchAgentRequest,
    SwitchModelRequest,
};
use crate::api::{AppError, OkResponse};
use crate::auth::{random_token, unix_seconds};
use crate::commands::enqueue_command;
use crate::history::record_audit;
use crate::objects::{list_provider_records, read_settings};
use crate::preview;
use crate::status::{
    MERGE_CLEANING, MERGE_CREATING_PR, MERGE_MERGING_LOCAL, MERGE_PR_OPEN, MERGE_PUSHING,
    NODE_ONLINE, OUTCOME_OK, TASK_DONE, TASK_FAILED, TASK_RUNNING,
};
use acp::SessionSummary;
use protocol::{
    GitCommandPayload, McpServerSettings, PlanReportEntry, PlanReportRequest, ProviderSettings,
    SessionCommand, SkillSettings, COMMAND_GIT_LOCAL_MERGE, COMMAND_GIT_PUSH_BRANCH,
    COMMAND_GIT_SYNC, COMMAND_RESUME_SESSION, COMMAND_SESSION_CLEANUP, COMMAND_START_SESSION,
    COMMAND_SWITCH_AGENT, COMMAND_SWITCH_MODEL, COMMAND_WORKTREE_CLEANUP, PROBE_READY,
};
use sqlx::Row;
use std::collections::{HashMap, HashSet};

const BUILTIN_SKILL_NAME: &str = "foundry";
const BUILTIN_SKILL_BODY: &str = "你在 Foundry（个人自托管的 agent 调度台）中运行。可用能力与使用时机：\n- 资源 / MCP：会话所在环境的资源由 Foundry 托管；SQL / SSH / S3 / SFTP / Redis 可在工作台直接打开，需要外部数据时说明要用的资源名称。\n- 项目与 Git：会话可绑定项目（Git 仓库与合入方式）；修改代码时在当前工作区分支内提交，合并或开 PR 交给 Foundry 的合入流程。\n- 工作区与附件：用户上传的附件保存在工作目录的 .foundry/attachments，引用附件时读取该目录。\n- 节点：命令在用户选择的节点上执行，需要环境信息时先查看当前工作目录。\n- 流程步骤：Foundry 会把计划步骤展示在会话中，保持步骤状态与实际进度一致。\n只在明确需要时使用这些能力，不要编造不存在的功能。";

fn builtin_skill() -> SkillSettings {
    SkillSettings {
        name: BUILTIN_SKILL_NAME.to_string(),
        body: BUILTIN_SKILL_BODY.to_string(),
    }
}

async fn bind_session_attachments(
    connection: &mut sqlx::SqliteConnection,
    root: &std::path::Path,
    session_id: &str,
    ids: &[String],
    payload: &mut serde_json::Value,
) -> Result<Vec<crate::attachments::AttachmentInfo>, AppError> {
    let attachments = crate::attachments::bind_attachments(connection, session_id, ids).await?;
    let payloads = crate::attachments::load_payloads(connection, root, session_id, ids).await?;
    if !payloads.is_empty() {
        insert_payload_attachments(payload, &payloads)?;
    }
    Ok(attachments)
}

fn insert_payload_attachments(
    payload: &mut serde_json::Value,
    payloads: &[protocol::SessionAttachmentPayload],
) -> Result<(), AppError> {
    let value = serde_json::to_value(payloads).map_err(crate::api::internal_error)?;
    let object = payload
        .as_object_mut()
        .ok_or_else(|| AppError::Internal("会话载荷不是对象".to_string()))?;
    object.insert("fd_attachments".to_string(), value);
    Ok(())
}

async fn insert_user_event(
    connection: &mut sqlx::SqliteConnection,
    session_id: &str,
    message: &str,
    attachments: &[crate::attachments::AttachmentInfo],
) -> Result<crate::events::SessionEvent, AppError> {
    if attachments.is_empty() {
        return crate::events::insert_event(connection, session_id, "user", message).await;
    }
    let body = if message.trim().is_empty() {
        "（已发送附件）"
    } else {
        message
    };
    crate::events::insert_event_full(
        connection,
        session_id,
        "user",
        body,
        "fd.attachments",
        &crate::attachments::summary(attachments),
    )
    .await
}

type PlanRowState = (String, Option<i64>, Option<i64>, i64, serde_json::Value);

struct PlanBundle {
    ctx: preview::PlanContext,
    settings: crate::objects::HubSettings,
    runtime_nodes: Vec<NodeProjection>,
    projects: Vec<preview::ProjectChoice>,
    providers: Vec<crate::objects::Provider>,
}

struct PollWork {
    session_id: String,
    title: String,
    work_dir: String,
    base_commit: String,
    branch: String,
    node: String,
    fd_node_id: String,
    project_id: String,
    pr_url: String,
    repo: String,
    base_branch: String,
    merge_strategy: String,
    platform: crate::git_platforms::GitPlatform,
    record: crate::git_platforms::GitPlatformRecord,
}

struct PullRequestWork {
    session_id: String,
    title: String,
    branch: String,
    repo: String,
    base_branch: String,
    merge_strategy: String,
    platform: crate::git_platforms::GitPlatform,
    record: crate::git_platforms::GitPlatformRecord,
}

struct IssueStart {
    number: i64,
    url: String,
    title: String,
    issue_title: String,
    message: String,
}

async fn issue_start(
    pool: &sqlx::SqlitePool,
    project_id: &str,
    request: &SessionCreateRequest,
) -> Result<Option<IssueStart>, AppError> {
    if request.issue_number == 0 {
        return Ok(None);
    }
    if project_id.trim().is_empty() {
        return Err(AppError::InvalidRequest(
            "从 issue 创建会话需要先选择项目".to_string(),
        ));
    }
    let Ok(number) = i64::try_from(request.issue_number) else {
        return Err(AppError::InvalidRequest(
            "issue 不存在或尚未同步".to_string(),
        ));
    };
    let row = sqlx::query(
        "SELECT title, body, url FROM project_issues WHERE project_id = ?1 AND number = ?2",
    )
    .bind(project_id)
    .bind(number)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::InvalidRequest("issue 不存在或尚未同步".to_string()))?;
    let issue_title: String = row.get(0);
    let body: String = row.get(1);
    let url: String = row.get(2);
    let header = format!("处理 issue #{}: {}", request.issue_number, issue_title);
    let context = if body.trim().is_empty() {
        format!("{header}\n{url}")
    } else {
        format!("{header}\n{url}\n\n{}", body.trim())
    };
    let message = if request.message.trim().is_empty() {
        context
    } else {
        format!("{context}\n\n{}", request.message.trim())
    };
    let title = if request.title.trim().is_empty() {
        format!("#{} {}", request.issue_number, issue_title)
            .chars()
            .take(60)
            .collect()
    } else {
        request.title.trim().to_string()
    };
    Ok(Some(IssueStart {
        number,
        url,
        title,
        issue_title,
        message,
    }))
}

struct HandoffTarget {
    project_id: String,
    environment: String,
    node: String,
    old_node: String,
    project_name: String,
}

#[derive(Clone, Debug, Default)]
struct GitCommandContext {
    project_id: String,
    git_url: String,
    base_branch: String,
    git_token: String,
    git_kind: String,
    project_slug: String,
    work_branch: String,
    merge_strategy: String,
}

fn pull_number_from_url(url: &str) -> Option<u64> {
    url.trim_end_matches('/')
        .rsplit('/')
        .next()
        .and_then(|segment| segment.parse::<u64>().ok())
}

impl RuntimeState {
    pub async fn sessions(
        &self,
        include_archived: bool,
    ) -> Result<Vec<crate::events::ChatSession>, AppError> {
        crate::events::list_sessions(&self.pool, include_archived).await
    }

    /// Sessions reported by nodes through `session/list` that have not been
    /// imported into the Hub yet. Only metadata is projected; the agent's
    /// private database is never read.
    pub async fn importable_sessions(&self) -> Result<Vec<ImportableSession>, AppError> {
        let rows = sqlx::query("SELECT name, environment, sessions FROM nodes ORDER BY name")
            .fetch_all(&self.pool)
            .await?;
        let imported: Vec<String> = sqlx::query_scalar(
            "SELECT agent_session_id FROM chat_sessions WHERE agent_session_id <> ''",
        )
        .fetch_all(&self.pool)
        .await?;
        let imported: HashSet<String> = imported.into_iter().collect();
        let mut out = Vec::new();
        for row in rows {
            let node: String = row.get(0);
            let environment: String = row.get(1);
            let raw: String = row.get(2);
            let sessions: Vec<SessionSummary> =
                serde_json::from_str(&raw).map_err(crate::api::internal_error)?;
            for session in sessions {
                if session.id.is_empty() || imported.contains(&session.id) {
                    continue;
                }
                let title = if session.title.trim().is_empty() {
                    session.id.clone()
                } else {
                    session.title
                };
                out.push(ImportableSession {
                    id: session.id,
                    title,
                    node: node.clone(),
                    agent: session.fd_agent.unwrap_or_default(),
                    environment: environment.clone(),
                    updated_at: session.fd_updated_at.unwrap_or_default().max(0) as u64,
                });
            }
        }
        out.sort_by(|left, right| {
            right
                .updated_at
                .cmp(&left.updated_at)
                .then_with(|| left.id.cmp(&right.id))
        });
        Ok(out)
    }

    /// Imports one session the node discovered through `session/list`. The
    /// Hub only records the ACP session id and metadata; the first follow-up
    /// uses `session/resume`, so history is never replayed.
    pub async fn import_session(
        &self,
        request: ImportSessionRequest,
    ) -> Result<crate::events::ChatSession, AppError> {
        let node = request.node.trim();
        let row = sqlx::query("SELECT environment, sessions FROM nodes WHERE name = ?1")
            .bind(node)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| AppError::InvalidRequest(format!("节点 {node} 不存在")))?;
        let environment: String = row.get(0);
        let raw: String = row.get(1);
        let sessions: Vec<SessionSummary> =
            serde_json::from_str(&raw).map_err(crate::api::internal_error)?;
        let summary = sessions
            .into_iter()
            .find(|session| session.id == request.session_id)
            .ok_or_else(|| AppError::InvalidRequest("节点没有找到这个会话".to_string()))?;
        let mut connection = self.pool.acquire().await?;
        if let Some(existing) =
            crate::events::find_session_by_agent_id(&mut connection, &summary.id).await?
        {
            drop(connection);
            return crate::events::fetch_session(&self.pool, &existing).await;
        }
        drop(connection);
        let id = random_token();
        let title = if summary.title.trim().is_empty() {
            summary.id.clone()
        } else {
            summary.title
        };
        let now = unix_seconds();
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO chat_sessions (id, title, message, environment, agent, model_provider, model, project_id, node, agent_session_id, bypass, status, created_at, updated_at, work_dir, fd_node_id) VALUES (?1, ?2, '', ?3, ?4, '', '', '', ?5, ?6, 0, ?7, ?8, ?8, ?9, ?5)",
        )
        .bind(&id)
        .bind(&title)
        .bind(&environment)
        .bind(summary.fd_agent.unwrap_or_default())
        .bind(node)
        .bind(&summary.id)
        .bind(TASK_DONE)
        .bind(now)
        .bind(&summary.cwd)
        .execute(&mut *tx)
        .await?;
        record_audit(
            &mut tx,
            &id,
            "会话导入",
            "页面",
            OUTCOME_OK,
            &format!("{title} · {environment} · {node}"),
        )
        .await?;
        tx.commit().await?;
        crate::events::fetch_session(&self.pool, &id).await
    }

    /// Everything the chat page needs to render its four selectors and the
    /// submit preview line.
    pub async fn session_options(
        &self,
        input: preview::SessionInput,
    ) -> Result<SessionOptions, AppError> {
        let bundle = self.plan_bundle().await?;
        let ctx = bundle.ctx;
        let agents: Vec<String> = ctx
            .nodes
            .iter()
            .flat_map(|node| node.agents.iter().cloned())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        let plan = preview::plan(&input, &ctx);
        Ok(SessionOptions {
            agents,
            environments: ctx.environments.clone(),
            providers: bundle.providers,
            projects: bundle.projects,
            nodes: bundle.runtime_nodes,
            default_environment: bundle.settings.default_environment,
            last_choices: bundle.settings.last_choices,
            preview: plan,
        })
    }

    pub(super) async fn plan_context(&self) -> Result<preview::PlanContext, AppError> {
        Ok(self.plan_bundle().await?.ctx)
    }

    async fn plan_bundle(&self) -> Result<PlanBundle, AppError> {
        let settings = read_settings(&self.pool).await?;
        let environments: Vec<String> =
            sqlx::query_scalar("SELECT name FROM environments ORDER BY name")
                .fetch_all(&self.pool)
                .await?;
        let runtime_nodes = self.nodes().await?;
        let projects = crate::projects::list_project_records(&self.pool)
            .await?
            .into_iter()
            .filter(|project| !project.archived)
            .map(|project| preview::ProjectChoice {
                id: project.id,
                name: project.name,
                environments: project.environments,
                defaults_text: crate::projects::defaults_summary(&project.defaults),
                git_repo: project.git_repo,
                base_branch: project.base_branch,
            })
            .collect::<Vec<_>>();
        let providers = list_provider_records(&self.pool).await?;
        let ctx = preview::PlanContext {
            environments: environments.clone(),
            default_environment: settings.default_environment.clone(),
            projects: projects.clone(),
            nodes: runtime_nodes
                .iter()
                .map(|node| preview::NodeChoice {
                    name: node.name.clone(),
                    environment: node.environment.clone(),
                    online: node.status == NODE_ONLINE,
                    agents: node
                        .agents
                        .iter()
                        .filter(|probe| probe.status == PROBE_READY)
                        .map(|probe| probe.id.clone())
                        .collect(),
                })
                .collect(),
            providers: providers
                .iter()
                .map(|provider| preview::ProviderChoice {
                    name: provider.name.clone(),
                    default_model: provider.default_model.clone(),
                    models: provider.models.clone(),
                })
                .collect(),
        };
        Ok(PlanBundle {
            ctx,
            settings,
            runtime_nodes,
            projects,
            providers,
        })
    }

    async fn git_context(
        &self,
        project_id: &str,
        session_id: &str,
    ) -> Result<GitCommandContext, AppError> {
        if project_id.trim().is_empty() {
            return Ok(GitCommandContext::default());
        }
        let row = sqlx::query(
            "SELECT name, git_platform_id, git_repo, base_branch, merge_strategy FROM projects WHERE id = ?1",
        )
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(GitCommandContext::default());
        };
        let name: String = row.get(0);
        let platform_id: String = row.get(1);
        let repo: String = row.get(2);
        let base_branch: String = row.get(3);
        let merge_strategy: String = row.get(4);
        let slug = preview::project_slug(&name);
        let short: String = session_id.chars().take(8).collect();
        let work_branch = format!("fd/{slug}/{short}");
        let mut ctx = GitCommandContext {
            project_id: project_id.to_string(),
            project_slug: slug,
            work_branch,
            base_branch: base_branch.clone(),
            merge_strategy,
            ..GitCommandContext::default()
        };
        if platform_id.trim().is_empty() || repo.trim().is_empty() {
            return Ok(ctx);
        }
        let platform_row = sqlx::query(
            "SELECT id, name, kind, base_url, clone_protocol, credential_enc, credential_hint FROM git_platforms WHERE id = ?1",
        )
        .bind(&platform_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(platform_row) = platform_row else {
            return Ok(ctx);
        };
        let record = crate::git_platforms::GitPlatformRecord {
            id: platform_row.get(0),
            name: platform_row.get(1),
            kind: platform_row.get(2),
            base_url: platform_row.get(3),
            clone_protocol: platform_row.get(4),
            credential_enc: platform_row.get(5),
            credential_hint: platform_row.get(6),
        };
        let platform = crate::git_platforms::GitPlatform {
            id: record.id.clone(),
            name: record.name.clone(),
            kind: record.kind.clone(),
            base_url: record.base_url.clone(),
            clone_protocol: record.clone_protocol.clone(),
            credential_hint: record.credential_hint.clone(),
        };
        ctx.git_url = crate::git_platforms::clone_url(&platform, &repo)?;
        ctx.git_kind = record.kind.clone();
        ctx.git_token = if record.clone_protocol == "https" {
            crate::git_platforms::decrypt_git_token(self.cipher.as_ref(), &record)?
        } else {
            String::new()
        };
        Ok(ctx)
    }

    pub async fn list_project_issues(
        &self,
        project_id: &str,
    ) -> Result<Vec<crate::git_platforms::GitIssue>, AppError> {
        let project =
            crate::projects::require_active_project(&self.pool, project_id.trim()).await?;
        if project.git_platform_id.trim().is_empty() || project.git_repo.trim().is_empty() {
            return Err(AppError::InvalidRequest(
                "项目未绑定 Git 平台与仓库，无法拉取 issue".to_string(),
            ));
        }
        let record = crate::git_platforms::get_git_platform_record(
            &self.pool,
            project.git_platform_id.trim(),
        )
        .await?;
        let platform = crate::git_platforms::GitPlatform {
            id: record.id.clone(),
            name: record.name.clone(),
            kind: record.kind.clone(),
            base_url: record.base_url.clone(),
            clone_protocol: record.clone_protocol.clone(),
            credential_hint: record.credential_hint.clone(),
        };
        let token = crate::git_platforms::decrypt_git_token(self.cipher.as_ref(), &record)?;
        let issues = crate::git_platforms::GitApiClient::new()
            .list_issues(&platform, &token, &project.git_repo)
            .await?;
        let now = unix_seconds();
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM project_issues WHERE project_id = ?1")
            .bind(&project.id)
            .execute(&mut *tx)
            .await?;
        for issue in &issues {
            let number = i64::try_from(issue.number)
                .map_err(|_| AppError::Internal("issue 编号超出范围".to_string()))?;
            let labels =
                serde_json::to_string(&issue.labels).map_err(crate::api::internal_error)?;
            sqlx::query(
                "INSERT INTO project_issues (project_id, number, title, body, state, labels, url, synced_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )
            .bind(&project.id)
            .bind(number)
            .bind(&issue.title)
            .bind(&issue.body)
            .bind(&issue.state)
            .bind(&labels)
            .bind(&issue.url)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(issues)
    }

    #[cfg(test)]
    pub async fn create_session(
        &self,
        request: SessionCreateRequest,
    ) -> Result<CreatedSession, AppError> {
        self.create_session_with_attachments(request, Vec::new())
            .await
    }

    pub async fn create_session_with_attachments(
        &self,
        request: SessionCreateRequest,
        attachment_ids: Vec<String>,
    ) -> Result<CreatedSession, AppError> {
        let ctx = self.plan_context().await?;
        let project = if request.project_id.trim().is_empty() {
            None
        } else {
            Some(
                crate::projects::require_active_project(&self.pool, request.project_id.trim())
                    .await?,
            )
        };
        let defaults = project
            .as_ref()
            .map(|project| project.defaults.clone())
            .unwrap_or_default();
        let agent = if request.agent.trim().is_empty() {
            defaults.agent.clone()
        } else {
            request.agent.clone()
        };
        let provider_choice = if request.provider.trim().is_empty() {
            defaults.provider.clone()
        } else {
            request.provider.clone()
        };
        let model_choice = if request.model.trim().is_empty() {
            defaults.model.clone()
        } else {
            request.model.clone()
        };
        let input = preview::SessionInput {
            agent,
            provider: provider_choice,
            model: model_choice,
            project_id: request.project_id.clone(),
            node: request.node.clone(),
            environment: request.environment.clone(),
        };
        let resolved = preview::resolve(&input, &ctx).map_err(AppError::InvalidRequest)?;
        let id = crate::auth::random_token();
        let issue = issue_start(&self.pool, request.project_id.trim(), &request).await?;
        let message = issue
            .as_ref()
            .map(|issue| issue.message.clone())
            .unwrap_or_else(|| request.message.clone());
        let title = issue
            .as_ref()
            .map(|issue| issue.title.clone())
            .unwrap_or_else(|| request.display_title());
        let (issue_number, issue_url, issue_title) = match issue.as_ref() {
            Some(issue) => (issue.number, issue.url.clone(), issue.issue_title.clone()),
            None => (0, String::new(), String::new()),
        };
        let now = unix_seconds();
        let provider = list_provider_records(&self.pool)
            .await?
            .into_iter()
            .find(|provider| provider.name == input.provider.trim());
        let model = if input.model.trim().is_empty() {
            provider
                .as_ref()
                .map(|provider| provider.default_model.clone())
                .unwrap_or_default()
        } else {
            input.model.trim().to_string()
        };
        let git_ctx = self.git_context(&resolved.project_id, &id).await?;
        let mut payload = self
            .start_session_payload(
                &id,
                &title,
                &input.agent,
                &message,
                &resolved.environment,
                &model,
                provider.as_ref(),
                request.bypass,
                &request.work_dir,
                "",
                &git_ctx,
            )
            .await?;
        let mut tx = self.pool.begin().await?;
        Self::require_node(&mut tx, &resolved.node).await?;
        sqlx::query(
            "INSERT INTO chat_sessions (id, title, message, environment, agent, model_provider, model, project_id, node, bypass, status, created_at, updated_at, work_dir, fd_work_branch, fd_node_id, fd_issue_number, fd_issue_url, fd_issue_title) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?12, ?13, ?14, ?9, ?15, ?16, ?17)",
        )
        .bind(&id)
        .bind(&title)
        .bind(&message)
        .bind(&resolved.environment)
        .bind(input.agent.trim())
        .bind(input.provider.trim())
        .bind(&model)
        .bind(&resolved.project_id)
        .bind(&resolved.node)
        .bind(request.bypass)
        .bind(TASK_RUNNING)
        .bind(now)
        .bind(request.work_dir.trim())
        .bind(&git_ctx.work_branch)
        .bind(issue_number)
        .bind(&issue_url)
        .bind(&issue_title)
        .execute(&mut *tx)
        .await?;
        let attachments = bind_session_attachments(
            &mut tx,
            &self.attachments_dir,
            &id,
            &attachment_ids,
            &mut payload,
        )
        .await?;
        let event = insert_user_event(&mut tx, &id, &message, &attachments).await?;
        let payload_text = payload.to_string();
        enqueue_command(
            &mut tx,
            &resolved.node,
            COMMAND_START_SESSION,
            &payload_text,
            self.cipher.as_ref(),
        )
        .await?;
        let audit_detail = format!(
            "agent={} model={} 项目={} 节点={}",
            input.agent.trim(),
            model,
            resolved.project_id,
            resolved.node
        );
        let choices = serde_json::to_string(&crate::objects::LastSessionChoices {
            agent: input.agent.trim().to_string(),
            provider: input.provider.trim().to_string(),
            model,
            project_id: resolved.project_id.clone(),
            node: request.node.trim().to_string(),
        })
        .map_err(crate::api::internal_error)?;
        sqlx::query(
            "INSERT INTO settings (key, value) VALUES ('session_last_choices', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )
        .bind(choices)
        .execute(&mut *tx)
        .await?;
        record_audit(&mut tx, &id, "会话创建", "页面", OUTCOME_OK, &audit_detail).await?;
        tx.commit().await?;
        #[rustfmt::skip]
        tracing::info!(session = %id, node = %resolved.node, environment = %resolved.environment, agent = %input.agent.trim(), project = %resolved.project_id, "session created");
        let session = crate::events::fetch_session(&self.pool, &id).await?;
        Ok(CreatedSession { session, event })
    }

    #[allow(clippy::too_many_arguments)]
    async fn start_session_payload(
        &self,
        id: &str,
        title: &str,
        agent: &str,
        message: &str,
        environment: &str,
        model: &str,
        provider: Option<&crate::objects::Provider>,
        bypass: bool,
        work_dir: &str,
        agent_session_id: &str,
        git_ctx: &GitCommandContext,
    ) -> Result<serde_json::Value, AppError> {
        let mut skills: Vec<SkillSettings> =
            sqlx::query_as::<_, (String, String)>("SELECT name, body FROM skills ORDER BY name")
                .fetch_all(&self.pool)
                .await
                .map_err(crate::api::internal_error)?
                .into_iter()
                .map(|(name, body)| SkillSettings { name, body })
                .collect();
        skills.push(builtin_skill());
        let rows = sqlx::query(
            "SELECT name, address, fd_sensitive, fd_session_grants FROM resources WHERE (environment = '' OR environment = ?1) AND mcp = 1 AND NOT EXISTS (SELECT 1 FROM environment_resources er WHERE er.environment = ?1 AND er.resource_id = resources.id AND er.enabled = 0) ORDER BY id",
        )
        .bind(environment)
        .fetch_all(&self.pool)
        .await?;
        let fd_mcp_servers = rows
            .into_iter()
            .filter(|row| {
                let sensitive = row.get::<i64, _>(2) == 1;
                let grants = row.get::<String, _>(3);
                !sensitive
                    || crate::environments::EnvironmentState::grant_list(&grants).contains(&id)
            })
            .map(|row| McpServerSettings {
                name: row.get(0),
                command: row.get(1),
                args: Vec::new(),
            })
            .collect();
        let fd_provider = match provider {
            Some(provider) => {
                let credential = self.provider_credential(&provider.name).await?;
                Some(ProviderSettings {
                    name: provider.name.clone(),
                    endpoint: provider.endpoint.clone(),
                    default_model: provider.default_model.clone(),
                    models: provider.models.clone(),
                    credential,
                })
            }
            None => None,
        };
        let command = SessionCommand {
            session_id: id.to_string(),
            title: title.to_string(),
            agent: agent.trim().to_string(),
            fd_message: message.to_string(),
            fd_model: model.to_string(),
            fd_provider,
            fd_skills: skills,
            fd_mcp_servers,
            fd_agent_session_id: agent_session_id.to_string(),
            fd_work_dir: work_dir.to_string(),
            fd_bypass: bypass,
            fd_project_id: git_ctx.project_id.clone(),
            fd_git_url: git_ctx.git_url.clone(),
            fd_base_branch: git_ctx.base_branch.clone(),
            fd_git_token: git_ctx.git_token.clone(),
            fd_git_kind: git_ctx.git_kind.clone(),
            fd_project_slug: git_ctx.project_slug.clone(),
            fd_work_branch: git_ctx.work_branch.clone(),
            fd_attachments: Vec::new(),
        };
        serde_json::to_value(command).map_err(crate::api::internal_error)
    }

    async fn provider_credential(&self, name: &str) -> Result<String, AppError> {
        let encrypted: Option<String> =
            sqlx::query_scalar("SELECT credential_enc FROM providers WHERE name = ?1")
                .bind(name)
                .fetch_optional(&self.pool)
                .await?;
        let encrypted = encrypted.unwrap_or_default();
        if encrypted.is_empty() {
            return Ok(String::new());
        }
        let failure = AppError::Internal("credential cipher is not configured".to_string());
        let cipher = self.cipher.as_ref().ok_or(failure)?;
        cipher.decrypt(&encrypted)
    }

    pub async fn session_events(
        &self,
        session_id: &str,
    ) -> Result<Vec<crate::events::SessionEvent>, AppError> {
        crate::events::fetch_session(&self.pool, session_id).await?;
        let mut connection = self.pool.acquire().await?;
        crate::events::list_events(&mut connection, session_id).await
    }

    pub async fn session_steps(
        &self,
        session_id: &str,
    ) -> Result<Vec<crate::events::SessionStep>, AppError> {
        crate::events::fetch_session(&self.pool, session_id).await?;
        crate::events::list_session_steps(&self.pool, session_id).await
    }

    pub async fn report_plan(
        &self,
        request: PlanReportRequest,
        fingerprint: &str,
    ) -> Result<OkResponse, AppError> {
        let mut tx = self.verified_tx(fingerprint, &request.node_name).await?;
        let explicit = request.fd_chat_session_id.trim();
        let mut session = None;
        if !explicit.is_empty() {
            session = sqlx::query_scalar::<_, String>(
                "SELECT id FROM chat_sessions WHERE id = ?1 AND node = ?2",
            )
            .bind(explicit)
            .bind(&request.node_name)
            .fetch_optional(&mut *tx)
            .await?;
        }
        if session.is_none() {
            session = crate::events::find_session_by_agent_id(&mut tx, &request.session_id).await?;
        }
        let Some(session_id) = session else {
            return Err(AppError::InvalidRequest(
                "agent session is not linked to a chat session".to_string(),
            ));
        };
        let entries: Vec<PlanReportEntry> = request
            .entries
            .into_iter()
            .filter(|entry| {
                !entry.content.trim().is_empty()
                    && matches!(
                        entry.status.as_str(),
                        "pending" | "in_progress" | "completed"
                    )
            })
            .collect();
        let rows = sqlx::query(
            "SELECT seq, status, started_at, finished_at, attempt, fd_detail FROM session_steps WHERE session_id = ?1",
        )
        .bind(&session_id)
        .fetch_all(&mut *tx)
        .await?;
        let mut old: HashMap<i64, PlanRowState> = HashMap::new();
        for row in rows {
            let detail: String = row.get(5);
            let detail: serde_json::Value =
                serde_json::from_str(&detail).unwrap_or_else(|_| serde_json::json!({}));
            old.insert(
                row.get(0),
                (row.get(1), row.get(2), row.get(3), row.get(4), detail),
            );
        }
        let now = unix_seconds();
        let mut snapshot = Vec::new();
        for (index, entry) in entries.iter().enumerate() {
            let seq = index as i64 + 1;
            let prior = old.get(&seq);
            let mut history = prior
                .and_then(|item| item.4.get("history"))
                .and_then(serde_json::Value::as_array)
                .cloned()
                .unwrap_or_default();
            let (started_at, finished_at, attempt) = match entry.status.as_str() {
                "pending" => match prior {
                    Some(item) => (item.1, item.2, item.3),
                    None => (None, None, 0),
                },
                "in_progress" => match prior {
                    None => (Some(now), None, 1),
                    Some(item) if item.0 == "in_progress" => (item.1, item.2, item.3),
                    Some(item) => {
                        if item.0 == "completed" {
                            history.push(serde_json::json!({
                                "started_at": item.1,
                                "finished_at": item.2,
                            }));
                        }
                        (Some(now), None, item.3 + 1)
                    }
                },
                _ => match prior {
                    None => (Some(now), Some(now), 1),
                    Some(item) if item.0 == "completed" => (item.1, item.2, item.3),
                    Some(item) => (Some(item.1.unwrap_or(now)), Some(now), item.3.max(1)),
                },
            };
            let detail = serde_json::json!({ "history": history });
            let detail_text = serde_json::to_string(&detail).map_err(crate::api::internal_error)?;
            sqlx::query(
                "INSERT INTO session_steps (session_id, seq, title, status, started_at, finished_at, attempt, fd_detail) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) ON CONFLICT(session_id, seq) DO UPDATE SET title = excluded.title, status = excluded.status, started_at = excluded.started_at, finished_at = excluded.finished_at, attempt = excluded.attempt, fd_detail = excluded.fd_detail",
            )
            .bind(&session_id)
            .bind(seq)
            .bind(entry.content.trim())
            .bind(&entry.status)
            .bind(started_at)
            .bind(finished_at)
            .bind(attempt)
            .bind(&detail_text)
            .execute(&mut *tx)
            .await?;
            snapshot.push(serde_json::json!({
                "seq": seq,
                "title": entry.content.trim(),
                "status": entry.status,
                "attempt": attempt,
                "started_at": started_at,
                "finished_at": finished_at,
            }));
        }
        sqlx::query("DELETE FROM session_steps WHERE session_id = ?1 AND seq > ?2")
            .bind(&session_id)
            .bind(entries.len() as i64)
            .execute(&mut *tx)
            .await?;
        let total = entries.len() as i64;
        let done = entries
            .iter()
            .filter(|entry| entry.status == "completed")
            .count() as i64;
        let current = entries
            .iter()
            .find(|entry| entry.status == "in_progress")
            .or_else(|| entries.iter().find(|entry| entry.status == "pending"))
            .map(|entry| entry.content.trim().to_string())
            .unwrap_or_default();
        sqlx::query(
            "UPDATE chat_sessions SET fd_flow = 'steps', fd_step_current = ?2, fd_step_done = ?3, fd_step_total = ?4, updated_at = ?5 WHERE id = ?1",
        )
        .bind(&session_id)
        .bind(&current)
        .bind(done)
        .bind(total)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        let body = format!("{done}/{total} 步完成 · 当前：{current}");
        let latest: Option<String> = sqlx::query_scalar(
            "SELECT body FROM session_events WHERE session_id = ?1 AND tool_name = 'fd.step' ORDER BY id DESC LIMIT 1",
        )
        .bind(&session_id)
        .fetch_optional(&mut *tx)
        .await?;
        if latest.as_deref() != Some(body.as_str()) {
            let detail = serde_json::to_string(&snapshot).map_err(crate::api::internal_error)?;
            crate::events::insert_event_full(
                &mut tx,
                &session_id,
                "tool",
                &body,
                "fd.step",
                &detail,
            )
            .await?;
        }
        tx.commit().await?;
        Ok(OkResponse { ok: true })
    }

    async fn validate_handoff_target(
        &self,
        old: &crate::events::ChatSession,
        request: &HandoffRequest,
    ) -> Result<HandoffTarget, AppError> {
        let project_id = request.project_id.trim().to_string();
        let environment = if request.environment.trim().is_empty() {
            old.environment.clone()
        } else {
            request.environment.trim().to_string()
        };
        let node = request.node.trim().to_string();
        if node.is_empty() {
            return Err(AppError::InvalidRequest("目标节点不能为空".to_string()));
        }
        let old_node = if old.fd_node_id.trim().is_empty() {
            old.node.clone()
        } else {
            old.fd_node_id.clone()
        };
        if project_id == old.project_id && node == old_node {
            return Err(AppError::InvalidRequest(
                "换项目与目标节点均未变化，无需新建交接会话".to_string(),
            ));
        }
        let project_name = if project_id.is_empty() {
            "无项目".to_string()
        } else {
            let project = crate::projects::require_active_project(&self.pool, &project_id).await?;
            if !project.environments.iter().any(|env| env == &environment) {
                return Err(AppError::InvalidRequest(format!(
                    "目标环境 {environment} 不在项目 {} 的环境列表中",
                    project.name
                )));
            }
            project.name
        };
        let node_row = sqlx::query("SELECT environment, last_seen FROM nodes WHERE name = ?1")
            .bind(&node)
            .fetch_optional(&self.pool)
            .await?;
        let Some(node_row) = node_row else {
            return Err(AppError::InvalidRequest(format!("节点 {node} 不存在")));
        };
        let node_env: String = node_row.get(0);
        let last_seen: i64 = node_row.get(1);
        if !super::state::online(last_seen as u64, unix_seconds() as u64) {
            return Err(AppError::InvalidRequest(format!("节点 {node} 当前离线")));
        }
        if node_env != environment {
            return Err(AppError::InvalidRequest(format!(
                "节点 {node} 不属于环境 {environment}"
            )));
        }
        Ok(HandoffTarget {
            project_id,
            environment,
            node,
            old_node,
            project_name,
        })
    }

    async fn handoff_prompt(
        &self,
        session_id: &str,
        old: &crate::events::ChatSession,
        old_node: &str,
        new_base: &str,
        message: &str,
    ) -> Result<(String, String), AppError> {
        let mut event_rows = sqlx::query(
            "SELECT kind, body FROM session_events WHERE session_id = ?1 ORDER BY id DESC LIMIT 300",
        )
        .bind(session_id)
        .fetch_all(&self.pool)
        .await?;
        event_rows.reverse();
        let mut users: Vec<String> = Vec::new();
        let mut agents: Vec<String> = Vec::new();
        for row in event_rows {
            let kind: String = row.get(0);
            let body: String = row.get(1);
            if kind == "user" {
                users.push(body);
            } else if kind == "agent" {
                agents.push(body);
            }
        }
        let tail = |items: &[String], count: usize| -> Vec<String> {
            let start = items.len().saturating_sub(count);
            items.iter().skip(start).cloned().collect()
        };
        let short_old: String = session_id.chars().take(8).collect();
        let base_title = old
            .title
            .split(" · 续自 #")
            .next()
            .unwrap_or(&old.title)
            .to_string();
        let title = format!("{base_title} · 续自 #{short_old}");
        let old_branch = if old.fd_work_branch.is_empty() {
            "（无）"
        } else {
            old.fd_work_branch.as_str()
        };
        let old_dir = if old.work_dir.is_empty() {
            "（未知）"
        } else {
            old.work_dir.as_str()
        };
        let old_commit = if old.base_commit.is_empty() {
            "（未记录）"
        } else {
            old.base_commit.as_str()
        };
        let mut context = format!(
            "【交接自会话 #{short_old}：{base_title}】\n原节点：{old_node}；原工作目录：{old_dir}；原分支：{old_branch}；基线 commit：{old_commit}\n跨节点时本地未提交改动不会自动带过来；新会话基于基线 {new_base}。\n"
        );
        let recent_users = tail(&users, 6);
        let recent_agents = tail(&agents, 4);
        if !recent_users.is_empty() || !recent_agents.is_empty() {
            context.push_str("最近对话：\n");
            for item in recent_users {
                context.push_str(&format!("user: {}\n", truncate_chars(&item, 500)));
            }
            for item in recent_agents {
                context.push_str(&format!("agent: {}\n", truncate_chars(&item, 500)));
            }
        }
        if !message.trim().is_empty() {
            context.push_str(&format!("【本次任务】\n{}\n", message.trim()));
        }
        Ok((title, truncate_chars(&context, 6000)))
    }

    pub async fn handoff_session(
        &self,
        session_id: &str,
        request: HandoffRequest,
    ) -> Result<CreatedSession, AppError> {
        let old = crate::events::fetch_session(&self.pool, session_id).await?;
        let target = self.validate_handoff_target(&old, &request).await?;
        let new_id = random_token();
        let git_ctx = self.git_context(&target.project_id, &new_id).await?;
        let new_base = if git_ctx.base_branch.is_empty() {
            "main".to_string()
        } else {
            git_ctx.base_branch.clone()
        };
        let (title, context) = self
            .handoff_prompt(
                session_id,
                &old,
                &target.old_node,
                &new_base,
                &request.message,
            )
            .await?;
        let provider = list_provider_records(&self.pool)
            .await?
            .into_iter()
            .find(|provider| provider.name == old.model_provider);
        let payload = self
            .start_session_payload(
                &new_id,
                &title,
                &old.agent,
                &context,
                &target.environment,
                &old.model,
                provider.as_ref(),
                old.bypass,
                "",
                "",
                &git_ctx,
            )
            .await?;
        let now = unix_seconds();
        let mut tx = self.pool.begin().await?;
        Self::require_node(&mut tx, &target.node).await?;
        sqlx::query(
            "INSERT INTO chat_sessions (id, title, message, environment, agent, model_provider, model, project_id, node, bypass, status, created_at, updated_at, work_dir, fd_work_branch, fd_node_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?12, '', ?13, ?9)",
        )
        .bind(&new_id)
        .bind(&title)
        .bind(&context)
        .bind(&target.environment)
        .bind(&old.agent)
        .bind(&old.model_provider)
        .bind(&old.model)
        .bind(&target.project_id)
        .bind(&target.node)
        .bind(old.bypass)
        .bind(TASK_RUNNING)
        .bind(now)
        .bind(&git_ctx.work_branch)
        .execute(&mut *tx)
        .await?;
        let event = crate::events::insert_event(&mut tx, &new_id, "user", &context).await?;
        enqueue_command(
            &mut tx,
            &target.node,
            COMMAND_START_SESSION,
            &payload.to_string(),
            self.cipher.as_ref(),
        )
        .await?;
        sqlx::query("UPDATE chat_sessions SET fd_transfer_to = ?1, updated_at = ?2 WHERE id = ?3")
            .bind(&new_id)
            .bind(now)
            .bind(session_id)
            .execute(&mut *tx)
            .await?;
        let new_short: String = new_id.chars().take(8).collect();
        crate::events::insert_event_full(
            &mut tx,
            session_id,
            "tool",
            &format!(
                "已转交至会话 #{new_short}（项目 {} / 节点 {}）",
                target.project_name, target.node
            ),
            "fd.handoff",
            "",
        )
        .await?;
        record_audit(
            &mut tx,
            session_id,
            "session.handoff",
            "页面",
            OUTCOME_OK,
            &format!("项目 {} · 节点 {}", target.project_name, target.node),
        )
        .await?;
        tx.commit().await?;
        let session = crate::events::fetch_session(&self.pool, &new_id).await?;
        Ok(CreatedSession { session, event })
    }

    pub async fn sync_session_branch(
        &self,
        session_id: &str,
    ) -> Result<crate::events::ChatSession, AppError> {
        let session = crate::events::fetch_session(&self.pool, session_id).await?;
        let not_git = "无项目或未绑定 Git 仓库的会话不能同步主分支";
        if session.project_id.trim().is_empty() {
            return Err(AppError::InvalidRequest(not_git.to_string()));
        }
        let repo: Option<String> =
            sqlx::query_scalar("SELECT git_repo FROM projects WHERE id = ?1")
                .bind(&session.project_id)
                .fetch_optional(&self.pool)
                .await?;
        if repo.unwrap_or_default().trim().is_empty() {
            return Err(AppError::InvalidRequest(not_git.to_string()));
        }
        if session.status == TASK_RUNNING
            || session.status == crate::permissions::SESSION_PENDING_DECISION
        {
            return Err(AppError::InvalidRequest(
                "会话正在执行或等待权限决定，暂不能同步主分支".to_string(),
            ));
        }
        if session.work_dir.trim().is_empty() {
            return Err(AppError::InvalidRequest(
                "会话还没有工作目录，不能同步主分支".to_string(),
            ));
        }
        let node = if session.fd_node_id.trim().is_empty() {
            session.node.clone()
        } else {
            session.fd_node_id.clone()
        };
        let last_seen: Option<i64> =
            sqlx::query_scalar("SELECT last_seen FROM nodes WHERE name = ?1")
                .bind(&node)
                .fetch_optional(&self.pool)
                .await?;
        match last_seen {
            None => {
                return Err(AppError::InvalidRequest(format!("节点 {node} 不存在")));
            }
            Some(seen) if !super::state::online(seen as u64, unix_seconds() as u64) => {
                return Err(AppError::InvalidRequest(format!(
                    "节点 {node} 当前离线，无法同步主分支"
                )));
            }
            Some(_) => {}
        }
        let git_ctx = self.git_context(&session.project_id, &session.id).await?;
        if git_ctx.git_url.is_empty() {
            return Err(AppError::InvalidRequest(not_git.to_string()));
        }
        let payload = GitCommandPayload {
            session_id: session.id.clone(),
            title: session.title.clone(),
            fd_project_id: session.project_id.clone(),
            fd_work_dir: session.work_dir.clone(),
            fd_base_branch: git_ctx.base_branch.clone(),
            fd_work_branch: session.fd_work_branch.clone(),
            fd_base_commit: session.base_commit.clone(),
            fd_git_url: git_ctx.git_url.clone(),
            fd_git_token: git_ctx.git_token.clone(),
            fd_git_kind: git_ctx.git_kind.clone(),
            fd_merge_strategy: git_ctx.merge_strategy.clone(),
            fd_force_cleanup: false,
            fd_repo_key: String::new(),
        };
        let now = unix_seconds();
        let mut tx = self.pool.begin().await?;
        Self::require_node(&mut tx, &node).await?;
        enqueue_command(
            &mut tx,
            &node,
            COMMAND_GIT_SYNC,
            &serde_json::to_string(&payload).map_err(crate::api::internal_error)?,
            self.cipher.as_ref(),
        )
        .await?;
        sqlx::query("UPDATE chat_sessions SET updated_at = ?1 WHERE id = ?2")
            .bind(now)
            .bind(session_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        crate::events::fetch_session(&self.pool, session_id).await
    }

    async fn require_online_node(&self, node: &str, action: &str) -> Result<(), AppError> {
        let last_seen: Option<i64> =
            sqlx::query_scalar("SELECT last_seen FROM nodes WHERE name = ?1")
                .bind(node)
                .fetch_optional(&self.pool)
                .await?;
        match last_seen {
            None => Err(AppError::InvalidRequest(format!("节点 {node} 不存在"))),
            Some(seen) if !super::state::online(seen as u64, unix_seconds() as u64) => Err(
                AppError::InvalidRequest(format!("节点 {node} 当前离线，无法{action}")),
            ),
            Some(_) => Ok(()),
        }
    }

    fn session_node(&self, session: &crate::events::ChatSession) -> String {
        if session.fd_node_id.trim().is_empty() {
            session.node.clone()
        } else {
            session.fd_node_id.clone()
        }
    }

    /// Starts one of the three merge strategies: `pr_manual` and `pr_auto`
    /// push the branch first, `local_merge` merges through a temporary
    /// worktree on the node. The five-state session status is untouched.
    pub async fn merge_session(
        &self,
        session_id: &str,
        request: MergeRequest,
    ) -> Result<crate::events::ChatSession, AppError> {
        let session = crate::events::fetch_session(&self.pool, session_id).await?;
        if session.project_id.trim().is_empty() {
            return Err(AppError::InvalidRequest(
                "会话未归属项目，不能合入；可使用标记完成".to_string(),
            ));
        }
        let project_row = sqlx::query(
            "SELECT archived, git_platform_id, git_repo, base_branch, merge_strategy FROM projects WHERE id = ?1",
        )
        .bind(&session.project_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(project_row) = project_row else {
            return Err(AppError::InvalidRequest(
                "项目不存在，不能合入；可使用标记完成".to_string(),
            ));
        };
        let archived: i64 = project_row.get(0);
        if archived != 0 {
            return Err(AppError::InvalidRequest(
                "项目已归档，请先恢复后再合入".to_string(),
            ));
        }
        let platform_id: String = project_row.get(1);
        let repo: String = project_row.get(2);
        let project_strategy: String = project_row.get(4);
        if platform_id.trim().is_empty() || repo.trim().is_empty() {
            return Err(AppError::InvalidRequest(
                "该项目未绑定 Git 平台仓库，不能合入，请使用标记完成".to_string(),
            ));
        }
        let strategy = match request
            .strategy
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            Some(raw) => {
                if !matches!(raw, "pr_manual" | "pr_auto" | "local_merge") {
                    return Err(AppError::InvalidRequest(format!("不支持的合入方式：{raw}")));
                }
                raw.to_string()
            }
            None => {
                if project_strategy.trim().is_empty() {
                    "pr_manual".to_string()
                } else {
                    project_strategy
                }
            }
        };
        if session.fd_work_branch.trim().is_empty() || session.work_dir.trim().is_empty() {
            return Err(AppError::InvalidRequest(
                "会话尚未建立工作目录，无法合入".to_string(),
            ));
        }
        if session.status == TASK_RUNNING
            || session.status == crate::permissions::SESSION_PENDING_DECISION
        {
            return Err(AppError::InvalidRequest(
                "会话正在执行或有待处理权限，请等待本轮完成后再合入".to_string(),
            ));
        }
        if session.status == TASK_DONE && !session.fd_pr_url.trim().is_empty() {
            return Err(AppError::InvalidRequest("该会话已合入完成".to_string()));
        }
        if !session.fd_merge_state.trim().is_empty() {
            return Err(AppError::InvalidRequest(
                "该会话已有进行中的合入/清理操作".to_string(),
            ));
        }
        let node = self.session_node(&session);
        self.require_online_node(&node, "合入").await?;
        let git_ctx = self.git_context(&session.project_id, &session.id).await?;
        if git_ctx.git_url.is_empty() {
            return Err(AppError::InvalidRequest(
                "该项目未绑定 Git 平台仓库，不能合入，请使用标记完成".to_string(),
            ));
        }
        let payload = GitCommandPayload {
            session_id: session.id.clone(),
            title: session.title.clone(),
            fd_project_id: session.project_id.clone(),
            fd_work_dir: session.work_dir.clone(),
            fd_base_branch: git_ctx.base_branch.clone(),
            fd_work_branch: session.fd_work_branch.clone(),
            fd_base_commit: session.base_commit.clone(),
            fd_git_url: git_ctx.git_url.clone(),
            fd_git_token: git_ctx.git_token.clone(),
            fd_git_kind: git_ctx.git_kind.clone(),
            fd_merge_strategy: strategy.clone(),
            fd_force_cleanup: false,
            fd_repo_key: String::new(),
        };
        let (kind, merge_state) = if strategy == "local_merge" {
            (COMMAND_GIT_LOCAL_MERGE, MERGE_MERGING_LOCAL)
        } else {
            (COMMAND_GIT_PUSH_BRANCH, MERGE_PUSHING)
        };
        let serialized = serde_json::to_string(&payload).map_err(crate::api::internal_error)?;
        let now = unix_seconds();
        let mut tx = self.pool.begin().await?;
        Self::require_node(&mut tx, &node).await?;
        enqueue_command(&mut tx, &node, kind, &serialized, self.cipher.as_ref()).await?;
        sqlx::query("UPDATE chat_sessions SET fd_merge_state = ?1, updated_at = ?2 WHERE id = ?3")
            .bind(merge_state)
            .bind(now)
            .bind(session_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        crate::events::fetch_session(&self.pool, session_id).await
    }

    /// Queues a worktree cleanup on the session's pinned node. The session
    /// status is not changed: only a confirmed merge marks it done.
    pub async fn cleanup_worktree(
        &self,
        session_id: &str,
        request: CleanupRequest,
    ) -> Result<crate::events::ChatSession, AppError> {
        let session = crate::events::fetch_session(&self.pool, session_id).await?;
        let not_git = "无项目或未绑定 Git 仓库的会话不能清理工作目录";
        if session.project_id.trim().is_empty() {
            return Err(AppError::InvalidRequest(not_git.to_string()));
        }
        let row: Option<(String, String)> =
            sqlx::query_as("SELECT git_platform_id, git_repo FROM projects WHERE id = ?1")
                .bind(&session.project_id)
                .fetch_optional(&self.pool)
                .await?;
        let Some((platform_id, repo)) = row else {
            return Err(AppError::InvalidRequest(not_git.to_string()));
        };
        if platform_id.trim().is_empty() || repo.trim().is_empty() {
            return Err(AppError::InvalidRequest(not_git.to_string()));
        }
        if session.work_dir.trim().is_empty() {
            return Err(AppError::InvalidRequest(
                "会话尚未建立工作目录，无法清理".to_string(),
            ));
        }
        if session.status == TASK_RUNNING
            || session.status == crate::permissions::SESSION_PENDING_DECISION
        {
            return Err(AppError::InvalidRequest(
                "会话正在执行或有待处理权限，请等待本轮完成后再清理".to_string(),
            ));
        }
        if !session.fd_merge_state.trim().is_empty() {
            return Err(AppError::InvalidRequest(
                "该会话已有进行中的合入/清理操作".to_string(),
            ));
        }
        let node = self.session_node(&session);
        self.require_online_node(&node, "清理工作目录").await?;
        let git_ctx = self.git_context(&session.project_id, &session.id).await?;
        let payload = GitCommandPayload {
            session_id: session.id.clone(),
            title: session.title.clone(),
            fd_project_id: session.project_id.clone(),
            fd_work_dir: session.work_dir.clone(),
            fd_base_branch: git_ctx.base_branch.clone(),
            fd_work_branch: session.fd_work_branch.clone(),
            fd_base_commit: session.base_commit.clone(),
            fd_git_url: git_ctx.git_url.clone(),
            fd_git_token: git_ctx.git_token.clone(),
            fd_git_kind: git_ctx.git_kind.clone(),
            fd_merge_strategy: git_ctx.merge_strategy.clone(),
            fd_force_cleanup: request.confirm_force,
            fd_repo_key: String::new(),
        };
        let serialized = serde_json::to_string(&payload).map_err(crate::api::internal_error)?;
        let now = unix_seconds();
        let mut tx = self.pool.begin().await?;
        Self::require_node(&mut tx, &node).await?;
        enqueue_command(
            &mut tx,
            &node,
            COMMAND_WORKTREE_CLEANUP,
            &serialized,
            self.cipher.as_ref(),
        )
        .await?;
        sqlx::query("UPDATE chat_sessions SET fd_merge_state = ?1, updated_at = ?2 WHERE id = ?3")
            .bind(MERGE_CLEANING)
            .bind(now)
            .bind(session_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        crate::events::fetch_session(&self.pool, session_id).await
    }

    /// Rejects archiving or deleting a session whose work is still in flight.
    async fn session_busy(&self, session: &crate::events::ChatSession) -> Result<(), AppError> {
        let pending: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM permission_requests WHERE session_id = ?1 AND status = '待批准'",
        )
        .bind(&session.id)
        .fetch_one(&self.pool)
        .await?;
        if session.status == TASK_RUNNING
            || session.status == crate::permissions::SESSION_PENDING_DECISION
            || pending > 0
        {
            return Err(AppError::InvalidRequest(
                "会话正在执行或有待处理权限，请等待本轮完成后再操作".to_string(),
            ));
        }
        if !session.fd_merge_state.trim().is_empty() || !session.fd_switch_state.trim().is_empty() {
            return Err(AppError::InvalidRequest(
                "该会话已有进行中的操作，请等待完成后再操作".to_string(),
            ));
        }
        Ok(())
    }

    /// Hides a session from the normal lists without deleting its records.
    pub async fn archive_session(
        &self,
        session_id: &str,
    ) -> Result<crate::events::ChatSession, AppError> {
        let session = crate::events::fetch_session(&self.pool, session_id).await?;
        self.session_busy(&session).await?;
        if session.archived {
            return Err(AppError::InvalidRequest("会话已归档".to_string()));
        }
        let mut tx = self.pool.begin().await?;
        sqlx::query("UPDATE chat_sessions SET archived = 1, updated_at = ?1 WHERE id = ?2")
            .bind(unix_seconds())
            .bind(session_id)
            .execute(&mut *tx)
            .await?;
        record_audit(
            &mut tx,
            session_id,
            "会话归档",
            "页面",
            OUTCOME_OK,
            &format!("节点={} 项目={}", session.node, session.project_id),
        )
        .await?;
        tx.commit().await?;
        crate::events::fetch_session(&self.pool, session_id).await
    }

    /// Brings an archived session back into the normal lists.
    pub async fn restore_session(
        &self,
        session_id: &str,
    ) -> Result<crate::events::ChatSession, AppError> {
        let session = crate::events::fetch_session(&self.pool, session_id).await?;
        if !session.archived {
            return Ok(session);
        }
        let mut tx = self.pool.begin().await?;
        sqlx::query("UPDATE chat_sessions SET archived = 0, updated_at = ?1 WHERE id = ?2")
            .bind(unix_seconds())
            .bind(session_id)
            .execute(&mut *tx)
            .await?;
        record_audit(
            &mut tx,
            session_id,
            "会话恢复",
            "页面",
            OUTCOME_OK,
            &format!("节点={} 项目={}", session.node, session.project_id),
        )
        .await?;
        tx.commit().await?;
        crate::events::fetch_session(&self.pool, session_id).await
    }

    /// Deletes an archived session: removes all Hub-side records and files,
    /// then asks the node to remove the session working directory (including
    /// `.foundry/attachments`). Active sessions and unarchived sessions are
    /// refused so the user cannot delete work in flight by accident.
    pub async fn delete_session(&self, session_id: &str) -> Result<(), AppError> {
        let session = crate::events::fetch_session(&self.pool, session_id).await?;
        if !session.archived {
            return Err(AppError::InvalidRequest("请先归档会话再删除".to_string()));
        }
        self.session_busy(&session).await?;
        let node = self.session_node(&session);
        let node_exists: bool = if node.trim().is_empty() {
            false
        } else {
            sqlx::query_scalar::<_, i64>("SELECT 1 FROM nodes WHERE name = ?1")
                .bind(&node)
                .fetch_optional(&self.pool)
                .await?
                .is_some()
        };
        let cleanup_queued = node_exists && !session.work_dir.trim().is_empty();
        let mut tx = self.pool.begin().await?;
        if cleanup_queued {
            let payload = GitCommandPayload {
                session_id: session.id.clone(),
                title: session.title.clone(),
                fd_project_id: session.project_id.clone(),
                fd_work_dir: session.work_dir.clone(),
                fd_base_branch: String::new(),
                fd_work_branch: session.fd_work_branch.clone(),
                fd_base_commit: session.base_commit.clone(),
                fd_git_url: String::new(),
                fd_git_token: String::new(),
                fd_git_kind: String::new(),
                fd_merge_strategy: String::new(),
                fd_force_cleanup: true,
                fd_repo_key: String::new(),
            };
            let serialized = serde_json::to_string(&payload).map_err(crate::api::internal_error)?;
            enqueue_command(
                &mut tx,
                &node,
                COMMAND_SESSION_CLEANUP,
                &serialized,
                self.cipher.as_ref(),
            )
            .await?;
        }
        crate::attachments::delete_session_attachments(&mut tx, &self.attachments_dir, session_id)
            .await?;
        for statement in [
            "DELETE FROM session_events WHERE session_id = ?1",
            "DELETE FROM session_steps WHERE session_id = ?1",
            "DELETE FROM permission_requests WHERE session_id = ?1",
            "DELETE FROM notifications WHERE task_id = ?1",
        ] {
            sqlx::query(statement)
                .bind(session_id)
                .execute(&mut *tx)
                .await?;
        }
        let grant_rows: Vec<(i64, String)> = sqlx::query_as(
            "SELECT id, fd_session_grants FROM resources WHERE fd_session_grants <> ''",
        )
        .fetch_all(&mut *tx)
        .await?;
        for (id, raw) in grant_rows {
            let remaining: Vec<&str> = crate::environments::EnvironmentState::grant_list(&raw)
                .into_iter()
                .filter(|item| *item != session_id)
                .collect();
            let next = remaining.join(",");
            if next != raw {
                sqlx::query("UPDATE resources SET fd_session_grants = ?1 WHERE id = ?2")
                    .bind(next)
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        sqlx::query("DELETE FROM chat_sessions WHERE id = ?1")
            .bind(session_id)
            .execute(&mut *tx)
            .await?;
        let detail = if cleanup_queued {
            format!("已删除会话并下发节点清理（节点 {node}）")
        } else if !node.trim().is_empty() && !node_exists && !session.work_dir.trim().is_empty() {
            format!("已删除会话；节点 {node} 不存在，未下发清理")
        } else {
            "已删除会话".to_string()
        };
        record_audit(&mut tx, session_id, "会话删除", "页面", OUTCOME_OK, &detail).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn merge_event(
        &self,
        session_id: &str,
        kind: &str,
        body: &str,
        tool_detail: &str,
    ) -> Result<(), AppError> {
        let mut conn = self.pool.acquire().await?;
        crate::events::insert_event_full(
            &mut conn,
            session_id,
            kind,
            body,
            "fd.merge",
            tool_detail,
        )
        .await?;
        Ok(())
    }

    /// Runs both transitions: create PRs for pushed branches, then poll open
    /// PRs for a merge. The background loop and the post-command hook share
    /// this one entry point.
    pub async fn process_git_transitions_once(&self) -> Result<usize, AppError> {
        let created = self.create_pull_requests_once().await?;
        let polled = self.poll_merged_prs_once().await?;
        Ok(created + polled)
    }

    async fn create_pull_requests_once(&self) -> Result<usize, AppError> {
        let rows = sqlx::query(
            "SELECT s.id, s.title, s.fd_work_branch, p.git_repo, p.base_branch, p.merge_strategy, gp.id, gp.name, gp.kind, gp.base_url, gp.clone_protocol, gp.credential_enc, gp.credential_hint FROM chat_sessions s JOIN projects p ON p.id = s.project_id JOIN git_platforms gp ON gp.id = p.git_platform_id WHERE s.fd_merge_state = ?1 AND s.fd_pr_url = ''",
        )
        .bind(MERGE_CREATING_PR)
        .fetch_all(&self.pool)
        .await?;
        let mut processed = 0;
        for row in rows {
            let request = PullRequestWork {
                session_id: row.get(0),
                title: row.get(1),
                branch: row.get(2),
                repo: row.get(3),
                base_branch: row.get(4),
                merge_strategy: row.get(5),
                platform: crate::git_platforms::GitPlatform {
                    id: row.get(6),
                    name: row.get(7),
                    kind: row.get(8),
                    base_url: row.get(9),
                    clone_protocol: row.get(10),
                    credential_hint: row.get(12),
                },
                record: crate::git_platforms::GitPlatformRecord {
                    id: row.get(6),
                    name: row.get(7),
                    kind: row.get(8),
                    base_url: row.get(9),
                    clone_protocol: row.get(10),
                    credential_enc: row.get(11),
                    credential_hint: row.get(12),
                },
            };
            if self.create_one_pull_request(request).await? {
                processed += 1;
            }
        }
        Ok(processed)
    }

    async fn create_one_pull_request(&self, request: PullRequestWork) -> Result<bool, AppError> {
        let session_id = request.session_id.clone();
        let token =
            match crate::git_platforms::decrypt_git_token(self.cipher.as_ref(), &request.record) {
                Ok(token) => token,
                Err(error) => {
                    self.fail_merge(&session_id, &error.to_string()).await?;
                    return Ok(true);
                }
            };
        let client = crate::git_platforms::GitApiClient::new();
        let pr_title = if request.title.trim().is_empty() {
            request.branch.clone()
        } else {
            request.title.clone()
        };
        let body = format!(
            "Foundry 会话 {session_id} 的改动：{} → {}",
            request.branch, request.base_branch
        );
        match client
            .create_pull_request(
                &request.platform,
                &token,
                &request.repo,
                &request.branch,
                &request.base_branch,
                &pr_title,
                &body,
            )
            .await
        {
            Ok(info) => {
                let changed = sqlx::query(
                    "UPDATE chat_sessions SET fd_pr_url = ?1, fd_merge_state = ?2, updated_at = ?3 WHERE id = ?4 AND fd_pr_url = ''",
                )
                .bind(&info.url)
                .bind(MERGE_PR_OPEN)
                .bind(unix_seconds())
                .bind(&session_id)
                .execute(&self.pool)
                .await?
                .rows_affected();
                if changed == 0 {
                    return Ok(false);
                }
                self.merge_event(
                    &session_id,
                    "tool",
                    &format!("已创建 PR/MR：{}", info.url),
                    &info.url,
                )
                .await?;
                if request.merge_strategy == "pr_auto" {
                    self.auto_merge_pull_request(&request, &token, &client, &info)
                        .await?;
                }
                Ok(true)
            }
            Err(error) => {
                let text = crate::git_platforms::sanitize(&error.to_string(), &token);
                self.fail_merge(&session_id, &text).await?;
                Ok(true)
            }
        }
    }

    async fn auto_merge_pull_request(
        &self,
        request: &PullRequestWork,
        token: &str,
        client: &crate::git_platforms::GitApiClient,
        info: &crate::git_platforms::PullRequestInfo,
    ) -> Result<(), AppError> {
        match client
            .merge_pull_request(&request.platform, token, &request.repo, info.number)
            .await
        {
            Ok(_) => {
                self.merge_event(
                    &request.session_id,
                    "tool",
                    "已发起自动合并，等待平台确认",
                    &info.url,
                )
                .await?;
            }
            Err(error) => {
                let text = crate::git_platforms::sanitize(&error.to_string(), token);
                self.merge_event(
                    &request.session_id,
                    "error",
                    &format!("自动合并失败：{text}"),
                    &info.url,
                )
                .await?;
                sqlx::query("UPDATE chat_sessions SET status = ?1, updated_at = ?2 WHERE id = ?3")
                    .bind(TASK_FAILED)
                    .bind(unix_seconds())
                    .bind(&request.session_id)
                    .execute(&self.pool)
                    .await?;
                tracing::warn!(session = %request.session_id, status = TASK_FAILED, "session status changed");
            }
        }
        Ok(())
    }

    async fn fail_merge(&self, session_id: &str, message: &str) -> Result<(), AppError> {
        self.merge_event(session_id, "error", &format!("合入失败：{message}"), "")
            .await?;
        sqlx::query(
            "UPDATE chat_sessions SET status = ?1, fd_merge_state = '', updated_at = ?2 WHERE id = ?3",
        )
        .bind(TASK_FAILED)
        .bind(unix_seconds())
        .bind(session_id)
        .execute(&self.pool)
        .await?;
        tracing::warn!(session = %session_id, status = TASK_FAILED, "session status changed");
        Ok(())
    }

    async fn poll_merged_prs_once(&self) -> Result<usize, AppError> {
        let rows = sqlx::query(
            "SELECT s.id, s.title, s.work_dir, s.base_commit, s.fd_work_branch, s.node, s.fd_node_id, s.project_id, s.fd_pr_url, p.git_repo, p.base_branch, p.merge_strategy, gp.id, gp.name, gp.kind, gp.base_url, gp.clone_protocol, gp.credential_enc, gp.credential_hint FROM chat_sessions s JOIN projects p ON p.id = s.project_id JOIN git_platforms gp ON gp.id = p.git_platform_id WHERE s.fd_merge_state = ?1 AND s.fd_pr_url <> ''",
        )
        .bind(MERGE_PR_OPEN)
        .fetch_all(&self.pool)
        .await?;
        let mut processed = 0;
        for row in rows {
            let work = PollWork {
                session_id: row.get(0),
                title: row.get(1),
                work_dir: row.get(2),
                base_commit: row.get(3),
                branch: row.get(4),
                node: row.get(5),
                fd_node_id: row.get(6),
                project_id: row.get(7),
                pr_url: row.get(8),
                repo: row.get(9),
                base_branch: row.get(10),
                merge_strategy: row.get(11),
                platform: crate::git_platforms::GitPlatform {
                    id: row.get(12),
                    name: row.get(13),
                    kind: row.get(14),
                    base_url: row.get(15),
                    clone_protocol: row.get(16),
                    credential_hint: row.get(18),
                },
                record: crate::git_platforms::GitPlatformRecord {
                    id: row.get(12),
                    name: row.get(13),
                    kind: row.get(14),
                    base_url: row.get(15),
                    clone_protocol: row.get(16),
                    credential_enc: row.get(17),
                    credential_hint: row.get(18),
                },
            };
            if self.poll_one_merged_pr(work).await? {
                processed += 1;
            }
        }
        Ok(processed)
    }

    async fn poll_one_merged_pr(&self, work: PollWork) -> Result<bool, AppError> {
        let Some(number) = pull_number_from_url(&work.pr_url) else {
            tracing::warn!(session_id = %work.session_id, pr_url = %work.pr_url, "cannot parse pull request number");
            return Ok(false);
        };
        let token = match crate::git_platforms::decrypt_git_token(
            self.cipher.as_ref(),
            &work.record,
        ) {
            Ok(token) => token,
            Err(error) => {
                tracing::warn!(session_id = %work.session_id, %error, "cannot decrypt git token for polling");
                return Ok(false);
            }
        };
        let client = crate::git_platforms::GitApiClient::new();
        let state = match client
            .pull_request_merged(&work.platform, &token, &work.repo, number)
            .await
        {
            Ok(state) => state,
            Err(error) => {
                let error = crate::git_platforms::sanitize(&error.to_string(), &token);
                tracing::warn!(session_id = %work.session_id, %error, "pull request polling failed");
                return Ok(false);
            }
        };
        if state.merged {
            self.finish_merged_pr(work, &token).await?;
            return Ok(true);
        }
        if state.closed_unmerged {
            self.merge_event(
                &work.session_id,
                "warn",
                "PR/MR 已关闭但未合并",
                &work.pr_url,
            )
            .await?;
            sqlx::query(
                "UPDATE chat_sessions SET fd_merge_state = '', updated_at = ?1 WHERE id = ?2",
            )
            .bind(unix_seconds())
            .bind(&work.session_id)
            .execute(&self.pool)
            .await?;
            return Ok(true);
        }
        Ok(false)
    }

    async fn finish_merged_pr(&self, work: PollWork, token: &str) -> Result<(), AppError> {
        let node = if work.fd_node_id.trim().is_empty() {
            work.node
        } else {
            work.fd_node_id
        };
        let cleaning = if work.work_dir.trim().is_empty() {
            None
        } else {
            let git_url =
                crate::git_platforms::clone_url(&work.platform, &work.repo).unwrap_or_default();
            let payload = GitCommandPayload {
                session_id: work.session_id.clone(),
                title: work.title,
                fd_project_id: work.project_id,
                fd_work_dir: work.work_dir,
                fd_base_branch: work.base_branch,
                fd_work_branch: work.branch,
                fd_base_commit: work.base_commit,
                fd_git_url: git_url,
                fd_git_token: token.to_string(),
                fd_git_kind: work.record.kind.clone(),
                fd_merge_strategy: work.merge_strategy,
                fd_force_cleanup: false,
                fd_repo_key: String::new(),
            };
            let serialized = serde_json::to_string(&payload).map_err(crate::api::internal_error)?;
            let mut tx = self.pool.begin().await?;
            enqueue_command(
                &mut tx,
                &node,
                COMMAND_WORKTREE_CLEANUP,
                &serialized,
                self.cipher.as_ref(),
            )
            .await?;
            tx.commit().await?;
            Some(MERGE_CLEANING)
        };
        sqlx::query(
            "UPDATE chat_sessions SET status = ?1, fd_merge_state = ?2, updated_at = ?3 WHERE id = ?4",
        )
        .bind(TASK_DONE)
        .bind(cleaning.unwrap_or(""))
        .bind(unix_seconds())
        .bind(&work.session_id)
        .execute(&self.pool)
        .await?;
        tracing::info!(session = %work.session_id, status = TASK_DONE, "session status changed");
        let message = if cleaning.is_some() {
            "PR/MR 已合并，正在清理工作目录"
        } else {
            "PR/MR 已合并，无需清理工作目录"
        };
        self.merge_event(&work.session_id, "tool", message, &work.pr_url)
            .await?;
        Ok(())
    }

    pub async fn switch_model(
        &self,
        session_id: &str,
        request: SwitchModelRequest,
    ) -> Result<OkResponse, AppError> {
        let session = crate::events::fetch_session(&self.pool, session_id).await?;
        if session.status == TASK_RUNNING {
            return Err(AppError::InvalidRequest(
                "会话正在运行，不能切换模型".to_string(),
            ));
        }
        if !session.fd_switch_state.trim().is_empty() {
            return Err(AppError::InvalidRequest(format!(
                "会话正在{}，请稍后再试",
                session.fd_switch_state
            )));
        }
        let node = self.session_node(&session);
        self.require_online_node(&node, "切换").await?;
        let provider_name = if request.provider.trim().is_empty() {
            session.model_provider.clone()
        } else {
            request.provider.trim().to_string()
        };
        let provider = list_provider_records(&self.pool)
            .await?
            .into_iter()
            .find(|provider| provider.name == provider_name);
        if !provider_name.is_empty() && provider.is_none() {
            return Err(AppError::InvalidRequest(format!(
                "模型提供商 {provider_name} 不存在"
            )));
        }
        let model = if request.model.trim().is_empty() {
            provider
                .as_ref()
                .map(|provider| provider.default_model.clone())
                .unwrap_or_default()
        } else {
            request.model.trim().to_string()
        };
        if model.is_empty() {
            return Err(AppError::InvalidRequest("请选择模型".to_string()));
        }
        let git_ctx = self.git_context(&session.project_id, &session.id).await?;
        let payload = self
            .start_session_payload(
                &session.id,
                &session.title,
                &session.agent,
                "",
                &session.environment,
                &model,
                provider.as_ref(),
                session.bypass,
                &session.work_dir,
                &session.agent_session_id,
                &git_ctx,
            )
            .await?;
        let mut tx = self.pool.begin().await?;
        Self::require_node(&mut tx, &node).await?;
        sqlx::query(
            "UPDATE chat_sessions SET fd_switch_state = '切换模型', updated_at = ?1 WHERE id = ?2",
        )
        .bind(unix_seconds())
        .bind(&session.id)
        .execute(&mut *tx)
        .await?;
        enqueue_command(
            &mut tx,
            &node,
            COMMAND_SWITCH_MODEL,
            &payload.to_string(),
            self.cipher.as_ref(),
        )
        .await?;
        record_audit(
            &mut tx,
            &session.id,
            "session.switch_model",
            "页面",
            OUTCOME_OK,
            &format!("模型={} 提供商={} 节点={}", model, provider_name, node),
        )
        .await?;
        tx.commit().await?;
        Ok(OkResponse { ok: true })
    }

    async fn switch_agent_prompt(
        &self,
        session_id: &str,
        old_agent: &str,
        message: &str,
    ) -> Result<String, AppError> {
        let mut event_rows = sqlx::query(
            "SELECT kind, body FROM session_events WHERE session_id = ?1 ORDER BY id DESC LIMIT 300",
        )
        .bind(session_id)
        .fetch_all(&self.pool)
        .await?;
        event_rows.reverse();
        let mut users: Vec<String> = Vec::new();
        let mut agents: Vec<String> = Vec::new();
        for row in event_rows {
            let kind: String = row.get(0);
            let body: String = row.get(1);
            if kind == "user" {
                users.push(body);
            } else if kind == "agent" {
                agents.push(body);
            }
        }
        let tail = |items: &[String], count: usize| -> Vec<String> {
            let start = items.len().saturating_sub(count);
            items.iter().skip(start).cloned().collect()
        };
        let mut context =
            format!("【同节点切换 agent】\n原 agent：{old_agent}；继续使用原工作目录与分支。\n");
        let recent_users = tail(&users, 6);
        let recent_agents = tail(&agents, 4);
        if !recent_users.is_empty() || !recent_agents.is_empty() {
            context.push_str("最近对话：\n");
            for item in recent_users {
                context.push_str(&format!("user: {}\n", truncate_chars(&item, 500)));
            }
            for item in recent_agents {
                context.push_str(&format!("agent: {}\n", truncate_chars(&item, 500)));
            }
        }
        if !message.trim().is_empty() {
            context.push_str(&format!("【本次任务】\n{}\n", message.trim()));
        }
        Ok(truncate_chars(&context, 6000))
    }

    pub async fn switch_agent(
        &self,
        session_id: &str,
        request: SwitchAgentRequest,
    ) -> Result<OkResponse, AppError> {
        let session = crate::events::fetch_session(&self.pool, session_id).await?;
        if session.status == TASK_RUNNING {
            return Err(AppError::InvalidRequest(
                "会话正在运行，不能切换 agent".to_string(),
            ));
        }
        if !session.fd_switch_state.trim().is_empty() {
            return Err(AppError::InvalidRequest(format!(
                "会话正在{}，请稍后再试",
                session.fd_switch_state
            )));
        }
        let agent = request.agent.trim().to_string();
        if agent.is_empty() {
            return Err(AppError::InvalidRequest("请选择 agent".to_string()));
        }
        let node = self.session_node(&session);
        self.require_online_node(&node, "切换").await?;
        let available = self
            .nodes()
            .await?
            .into_iter()
            .find(|projection| projection.name == node)
            .map(|projection| {
                projection
                    .agents
                    .iter()
                    .any(|probe| probe.id == agent && probe.status == PROBE_READY)
            })
            .unwrap_or(false);
        if !available {
            return Err(AppError::InvalidRequest(format!(
                "节点 {node} 没有可用的 {agent}"
            )));
        }
        let provider = list_provider_records(&self.pool)
            .await?
            .into_iter()
            .find(|provider| provider.name == session.model_provider);
        let context = self
            .switch_agent_prompt(&session.id, &session.agent, &request.message)
            .await?;
        let git_ctx = self.git_context(&session.project_id, &session.id).await?;
        let payload = self
            .start_session_payload(
                &session.id,
                &session.title,
                &agent,
                &context,
                &session.environment,
                &session.model,
                provider.as_ref(),
                session.bypass,
                &session.work_dir,
                &session.agent_session_id,
                &git_ctx,
            )
            .await?;
        let mut tx = self.pool.begin().await?;
        Self::require_node(&mut tx, &node).await?;
        sqlx::query(
            "UPDATE permission_requests SET status = '已过期', updated_at = ?1 WHERE session_id = ?2 AND status = '待批准'",
        )
        .bind(unix_seconds())
        .bind(&session.id)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE chat_sessions SET fd_switch_state = '切换 agent', updated_at = ?1 WHERE id = ?2",
        )
        .bind(unix_seconds())
        .bind(&session.id)
        .execute(&mut *tx)
        .await?;
        enqueue_command(
            &mut tx,
            &node,
            COMMAND_SWITCH_AGENT,
            &payload.to_string(),
            self.cipher.as_ref(),
        )
        .await?;
        record_audit(
            &mut tx,
            &session.id,
            "session.switch_agent",
            "页面",
            OUTCOME_OK,
            &format!("agent={} 节点={}", agent, node),
        )
        .await?;
        tx.commit().await?;
        Ok(OkResponse { ok: true })
    }

    #[cfg(test)]
    pub async fn resume_session(
        &self,
        request: SessionResumeRequest,
    ) -> Result<OkResponse, AppError> {
        self.resume_session_with_attachments(request, Vec::new())
            .await
    }

    pub async fn resume_session_with_attachments(
        &self,
        request: SessionResumeRequest,
        attachment_ids: Vec<String>,
    ) -> Result<OkResponse, AppError> {
        let session = find_session_for_resume(&self.pool, &request.session_id).await?;
        if let Some(session) = session.as_ref() {
            if !session.fd_switch_state.trim().is_empty() {
                return Err(AppError::InvalidRequest(format!(
                    "会话正在{}，请稍后再试",
                    session.fd_switch_state
                )));
            }
        }
        let (hub_id, node, mut payload) = match session {
            Some(session) => {
                // Node stickiness: a session always runs on the node that
                // created its working directory, whatever the caller asked.
                let node = if session.fd_node_id.trim().is_empty() {
                    session.node.clone()
                } else {
                    session.fd_node_id.clone()
                };
                let last_seen: Option<i64> =
                    sqlx::query_scalar("SELECT last_seen FROM nodes WHERE name = ?1")
                        .bind(&node)
                        .fetch_optional(&self.pool)
                        .await?;
                match last_seen {
                    None => {
                        return Err(AppError::InvalidRequest(format!("节点 {node} 不存在")));
                    }
                    Some(seen) if !super::state::online(seen as u64, unix_seconds() as u64) => {
                        return Err(AppError::InvalidRequest(format!(
                            "节点 {node} 当前离线，工作目录 {} 在其本地，无法继续执行；请换节点新建会话",
                            session.work_dir
                        )));
                    }
                    Some(_) => {}
                }
                let provider = list_provider_records(&self.pool)
                    .await?
                    .into_iter()
                    .find(|provider| provider.name == session.model_provider);
                let agent = session.agent.clone();
                let git_ctx = self.git_context(&session.project_id, &session.id).await?;
                let payload = self
                    .start_session_payload(
                        &session.id,
                        &session.title,
                        &agent,
                        &request.fd_message,
                        &session.environment,
                        &session.model,
                        provider.as_ref(),
                        session.bypass,
                        &session.work_dir,
                        &session.agent_session_id,
                        &git_ctx,
                    )
                    .await?;
                (session.id, node, payload)
            }
            None => (
                request.session_id.clone(),
                request.fd_node.clone(),
                serde_json::json!({
                    "session_id": request.session_id,
                    "title": request.fd_message.trim(),
                    "agent": request.fd_agent,
                    "fd_message": request.fd_message,
                }),
            ),
        };
        let node = node.clone();
        let mut tx = self.pool.begin().await?;
        Self::require_node(&mut tx, &node).await?;
        sqlx::query("UPDATE chat_sessions SET status = ?1, updated_at = ?2, fd_node_id = COALESCE(NULLIF(fd_node_id, ''), ?4) WHERE id = ?3")
            .bind(TASK_RUNNING)
            .bind(unix_seconds())
            .bind(&hub_id)
            .bind(&node)
            .execute(&mut *tx)
            .await?;
        tracing::info!(session = %hub_id, status = TASK_RUNNING, "session status changed");
        let attachments = bind_session_attachments(
            &mut tx,
            &self.attachments_dir,
            &hub_id,
            &attachment_ids,
            &mut payload,
        )
        .await?;
        if !request.fd_message.trim().is_empty() || !attachments.is_empty() {
            insert_user_event(&mut tx, &hub_id, &request.fd_message, &attachments).await?;
        }
        enqueue_command(
            &mut tx,
            &node,
            COMMAND_RESUME_SESSION,
            &payload.to_string(),
            self.cipher.as_ref(),
        )
        .await?;
        record_audit(
            &mut tx,
            &request.session_id,
            "session/resume",
            "页面",
            OUTCOME_OK,
            &format!(
                "节点={} 消息长度={}",
                node,
                request.fd_message.chars().count()
            ),
        )
        .await?;
        tx.commit().await?;
        Ok(OkResponse { ok: true })
    }

    pub async fn report_permission(
        &self,
        report: protocol::PermissionReport,
        fingerprint: &str,
    ) -> Result<crate::permissions::PermissionView, AppError> {
        let tx = self.verified_tx(fingerprint, &report.node_name).await?;
        tx.commit().await?;
        crate::permissions::record_request(&self.pool, &report.node_name, &report.request).await
    }

    pub async fn session_permission(
        &self,
        session_id: &str,
    ) -> Result<Option<crate::permissions::PermissionView>, AppError> {
        crate::events::fetch_session(&self.pool, session_id).await?;
        crate::permissions::current(&self.pool, session_id).await
    }

    pub async fn decide_permission(
        &self,
        session_id: &str,
        request_id: &str,
        decision: &str,
    ) -> Result<crate::permissions::PermissionView, AppError> {
        crate::permissions::decide(&self.pool, session_id, request_id, decision).await
    }

    pub async fn set_session_bypass(
        &self,
        session_id: &str,
        enabled: bool,
    ) -> Result<(), AppError> {
        crate::permissions::set_bypass(&self.pool, session_id, enabled).await
    }

    pub async fn notifications(&self) -> Result<Vec<NotificationRecord>, AppError> {
        let rows = sqlx::query_as::<_, NotificationRow>(
            "SELECT id, kind, title, meta, read, task_id, context FROM notifications ORDER BY id DESC",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut records = Vec::new();
        for row in rows {
            let context: Option<HashMap<String, String>> = row
                .context
                .map(|body| serde_json::from_str(&body).map_err(crate::api::internal_error))
                .transpose()?;
            records.push(NotificationRecord {
                id: row.id as u64,
                kind: row.kind,
                title: row.title,
                meta: row.meta,
                read: row.read,
                task_id: row.task_id,
                context,
            });
        }
        Ok(records)
    }

    pub async fn read_all(&self) -> Result<OkResponse, AppError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("UPDATE notifications SET read = 1 WHERE read = 0")
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(OkResponse { ok: true })
    }

    pub async fn mark_session_done(
        &self,
        session_id: &str,
    ) -> Result<crate::events::ChatSession, AppError> {
        let session = crate::events::fetch_session(&self.pool, session_id).await?;
        if !session.fd_switch_state.trim().is_empty() {
            return Err(AppError::InvalidRequest(format!(
                "会话正在{}，请稍后再试",
                session.fd_switch_state
            )));
        }
        if session.status == TASK_RUNNING {
            return Err(AppError::InvalidRequest(
                "会话正在执行，请等本轮结束后再标记完成".to_string(),
            ));
        }
        if session.status == crate::permissions::SESSION_PENDING_DECISION {
            return Err(AppError::InvalidRequest(
                "会话有待决定的权限请求，请先处理后再标记完成".to_string(),
            ));
        }
        sqlx::query("UPDATE chat_sessions SET status = ?1, updated_at = ?2 WHERE id = ?3")
            .bind(TASK_DONE)
            .bind(unix_seconds())
            .bind(session_id)
            .execute(&self.pool)
            .await?;
        tracing::info!(session = %session_id, status = TASK_DONE, "session status changed");
        crate::events::fetch_session(&self.pool, session_id).await
    }

    pub async fn audit(&self) -> Result<Vec<AuditRecord>, AppError> {
        let rows = sqlx::query_as::<_, AuditRow>(
            "SELECT id, object, action, source, result, detail, at FROM audit ORDER BY id DESC",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| AuditRecord {
                id: row.id as u64,
                object: row.object,
                action: row.action,
                source: row.source,
                result: row.result,
                detail: row.detail,
                at: row.at as u64,
            })
            .collect())
    }
}

fn truncate_chars(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let mut out: String = text.chars().take(limit).collect();
    out.push('…');
    out
}

/// Resumes a conversation by its Hub id or the agent session id recorded on
/// it; a resume without a row still forwards the request verbatim.
async fn find_session_for_resume(
    pool: &sqlx::SqlitePool,
    id: &str,
) -> Result<Option<crate::events::ChatSession>, AppError> {
    let row = sqlx::query(&format!(
        "SELECT {} FROM chat_sessions WHERE id = ?1 OR agent_session_id = ?1 LIMIT 1",
        crate::events::SESSION_COLUMNS
    ))
    .bind(id)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(crate::events::session_from_row))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attachment_payload_requires_an_object() {
        let payloads = vec![protocol::SessionAttachmentPayload {
            id: "attachment-1".to_string(),
            name: "a.txt".to_string(),
            mime: "text/plain".to_string(),
            size: 2,
            data_base64: "aGk=".to_string(),
        }];
        let mut object = serde_json::json!({});
        insert_payload_attachments(&mut object, &payloads).unwrap();
        assert!(object.get("fd_attachments").is_some());
        let mut scalar = serde_json::json!("not-an-object");
        let error = insert_payload_attachments(&mut scalar, &payloads).unwrap_err();
        assert!(error.to_string().contains("会话载荷不是对象"));
    }

    #[test]
    fn pure_helpers_cover_empty_tokens_slugs_and_truncation() {
        assert_eq!(
            pull_number_from_url("https://github.com/a/b/pull/7/"),
            Some(7)
        );
        assert_eq!(pull_number_from_url("https://github.com/a/b"), None);
        assert_eq!(preview::project_slug("A B!"), "a-b");
        assert_eq!(preview::project_slug("!!!"), "project");
        assert_eq!(truncate_chars("短文本", 10), "短文本");
        assert_eq!(truncate_chars("一二三四五", 2), "一二…");
    }

    #[tokio::test]
    async fn git_context_branch_uses_the_shared_non_ascii_project_fallback() {
        let pool = crate::db::open_in_memory().await.unwrap();
        sqlx::query("INSERT INTO environments (name) VALUES ('work')")
            .execute(&pool)
            .await
            .unwrap();
        let project = crate::projects::ProjectStore::new(pool.clone())
            .create(crate::projects::ProjectRequest {
                name: "项目甲".to_string(),
                environments: vec!["work".to_string()],
                git_platform_id: String::new(),
                git_repo: String::new(),
                base_branch: String::new(),
                defaults: None,
                merge_strategy: String::new(),
            })
            .await
            .unwrap();
        let state = crate::runtime::state::RuntimeState::from_pool(pool);
        let ctx = state
            .git_context(&project.id, "abcd1234efgh")
            .await
            .unwrap();
        assert_eq!(ctx.project_slug, "project");
        assert_eq!(ctx.work_branch, "fd/project/abcd1234");
    }
}
