use crate::{
    acp_client, launch_for_entry, lock, post_signed, session_reply, workspace, Config,
    DecisionTable, Registry,
};
use acp::SessionSummary;
use base64::Engine;
use identity::KeyPair;
use protocol::{
    GitCommandPayload, NodeCommand, SessionAttachmentPayload, SessionCommand, SessionEventInput,
    SessionEventReport, COMMAND_GIT_LOCAL_MERGE, COMMAND_GIT_PUSH_BRANCH, COMMAND_GIT_SYNC,
    COMMAND_PERMISSION_DECISION, COMMAND_RESUME_SESSION, COMMAND_SESSION_CLEANUP,
    COMMAND_START_SESSION, COMMAND_SWITCH_AGENT, COMMAND_SWITCH_MODEL, COMMAND_WORKTREE_CLEANUP,
    NODE_EVENTS_PATH, NODE_PERMISSION_PATH, NODE_PLAN_PATH, SESSION_NEW, SESSION_RESUME,
};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Resolve the binary to run plus the agent label to report for it. An empty
/// label means "pick one", and the picked agent is returned so the session row
/// carries the real agent instead of the blank the web sent.
pub(crate) async fn agent_bin(
    client: &reqwest::Client,
    hub: &str,
    agent: &str,
    key: &KeyPair,
) -> Result<(PathBuf, Vec<String>, String), Box<dyn std::error::Error>> {
    let registry = Registry::fetch(client, hub, key).await?;
    // An empty agent means "pick one": the web sends no label for its auto
    // option, so matching display text here would be a second source of truth.
    let entry = if agent.is_empty() {
        registry
            .entries
            .iter()
            .find(|entry| launch_for_entry(entry, &registry.manual_bins).is_some())
    } else {
        registry
            .entries
            .iter()
            .find(|entry| entry.id == agent || entry.name == agent)
    };
    let entry = entry.ok_or_else(|| format!("agent {agent} not found"))?;
    let launch = launch_for_entry(entry, &registry.manual_bins)
        .ok_or_else(|| format!("agent {} has no binary", entry.id))?;
    Ok((launch.bin, launch.args, entry.id.clone()))
}

/// Builds the environment for the agent process started for one session.
/// Provider context travels through ACP `_meta`, not process environment
/// variables; only skills are materialized as files for this turn.
pub(crate) fn session_env(
    request: &SessionCommand,
    base: &Path,
) -> Result<Vec<(String, String)>, Box<dyn std::error::Error>> {
    let mut env = Vec::new();
    if !request.fd_skills.is_empty() {
        let dir = base.join("skills");
        std::fs::create_dir_all(&dir)?;
        for skill in &request.fd_skills {
            std::fs::write(dir.join(skill_file_name(&skill.name)), &skill.body)?;
        }
        env.push((
            "FD_SKILLS_DIR".to_string(),
            dir.to_string_lossy().into_owned(),
        ));
    }
    Ok(env)
}

/// The effective model for a session: an explicit choice wins, otherwise the
/// provider's default model is used.
fn effective_model(request: &SessionCommand) -> String {
    if !request.fd_model.is_empty() {
        return request.fd_model.clone();
    }
    request
        .fd_provider
        .as_ref()
        .map(|provider| provider.default_model.clone())
        .unwrap_or_default()
}

/// ACP extension metadata carried on `session/new` and `session/resume`.
/// Provider settings stay out of the agent's process environment, and the
/// credential never reaches logs or the persisted command payload.
pub(crate) fn session_meta(request: &SessionCommand) -> Option<serde_json::Value> {
    let mut foundry = serde_json::Map::new();
    if let Some(provider) = &request.fd_provider {
        let mut meta = serde_json::Map::new();
        for (key, value) in [
            ("name", provider.name.as_str()),
            ("endpoint", provider.endpoint.as_str()),
            ("defaultModel", provider.default_model.as_str()),
        ] {
            if !value.is_empty() {
                meta.insert(
                    key.to_string(),
                    serde_json::Value::String(value.to_string()),
                );
            }
        }
        if !provider.credential.is_empty() {
            meta.insert(
                "credential".to_string(),
                serde_json::Value::String(provider.credential.clone()),
            );
        }
        if !meta.is_empty() {
            foundry.insert("provider".to_string(), serde_json::Value::Object(meta));
        }
    }
    let model = effective_model(request);
    if !model.is_empty() {
        foundry.insert("model".to_string(), serde_json::Value::String(model));
    }
    if foundry.is_empty() {
        None
    } else {
        Some(serde_json::json!({ "foundry": foundry }))
    }
}

/// Keeps a skill name safe as a single file name so a name delivered by the
/// Hub can never write outside the skills directory.
pub(crate) fn skill_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "skill".to_string()
    } else {
        format!("{cleaned}.md")
    }
}

pub(crate) fn attachment_file_name(name: &str) -> Result<String, String> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or_default().trim();
    if base.is_empty()
        || base == "."
        || base == ".."
        || base.chars().any(char::is_control)
        || base.chars().count() > 255
    {
        return Err("附件文件名无效".to_string());
    }
    Ok(base.to_string())
}

pub(crate) fn attachment_dir_name(id: &str) -> String {
    let cleaned: String = id
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '-' || character == '_' {
                character
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "attachment".to_string()
    } else {
        cleaned
    }
}

pub(crate) fn file_uri(path: &Path) -> Result<String, String> {
    url::Url::from_file_path(path)
        .map(|url| url.to_string())
        .map_err(|_| format!("无法生成附件链接：{}", path.display()))
}

fn attachment_content_blocks(
    work_dir: &Path,
    attachments: &[SessionAttachmentPayload],
) -> Result<Vec<serde_json::Value>, String> {
    if attachments.is_empty() {
        return Ok(Vec::new());
    }
    let root = work_dir.join(".foundry").join("attachments");
    let mut blocks = Vec::with_capacity(attachments.len());
    for attachment in attachments {
        let name = attachment_file_name(&attachment.name)?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(attachment.data_base64.as_bytes())
            .map_err(|_| format!("附件 {} 不是有效的 base64", attachment.name))?;
        let dir = root.join(attachment_dir_name(&attachment.id));
        std::fs::create_dir_all(&dir)
            .map_err(|error| format!("无法创建附件目录 {}: {error}", dir.display()))?;
        let path = dir.join(&name);
        std::fs::write(&path, &bytes)
            .map_err(|error| format!("无法保存附件 {}: {error}", path.display()))?;
        if attachment.mime.starts_with("image/") {
            blocks.push(serde_json::json!({
                "type": "image",
                "data": attachment.data_base64,
                "mimeType": attachment.mime,
            }));
        } else {
            blocks.push(serde_json::json!({
                "type": "resource_link",
                "uri": file_uri(&path)?,
                "name": attachment.name,
                "mimeType": attachment.mime,
                "size": bytes.len(),
            }));
        }
    }
    Ok(blocks)
}

pub(crate) fn prompt_content_blocks(
    work_dir: &Path,
    message: &str,
    attachments: &[SessionAttachmentPayload],
) -> Result<Vec<serde_json::Value>, String> {
    let mut blocks = Vec::new();
    if !message.is_empty() {
        blocks.push(serde_json::json!({ "type": "text", "text": message }));
    }
    blocks.extend(attachment_content_blocks(work_dir, attachments)?);
    Ok(blocks)
}

pub(crate) struct LiveSession {
    pub(crate) summary: SessionSummary,
    pub(crate) process: acp_client::AcpProcess,
    /// Hub chat session id whose turns run on this process, if started from a command.
    pub(crate) chat_id: String,
    pub(crate) base_commit: String,
    pub(crate) work_branch: String,
    /// Models advertised by the agent in `session/new` / `session/resume`.
    pub(crate) models: Vec<String>,
    /// `configOptions` id of the model selector when the agent exposes one.
    pub(crate) model_option_id: Option<String>,
}

pub(crate) fn live_summaries(sessions: &[LiveSession]) -> Vec<SessionSummary> {
    sessions
        .iter()
        .map(|session| session.summary.clone())
        .collect()
}

/// A session report replaces the Hub's whole list, so live sessions must ride
/// along with every scan result or the Hub would drop them.
///
/// A live row and a scanned row for the same session both belong to this
/// node, and the live row is the newer look, so it replaces the scanned row
/// instead of showing the same session twice.
pub(crate) fn merged_sessions(
    scanned: &[SessionSummary],
    live: &[SessionSummary],
) -> Vec<SessionSummary> {
    let mut merged: Vec<SessionSummary> = scanned
        .iter()
        .filter(|row| !live.iter().any(|session| session.id == row.id))
        .cloned()
        .collect();
    merged.extend(live.iter().cloned());
    merged
}

/// The scan sees `updatedAt` from the agent; `live` rows are written when the
/// session was started, so the node stamps them itself.
pub(crate) fn session_summary(
    id: &str,
    title: &str,
    cwd: &str,
    config: &Config,
    agent: Option<&str>,
) -> SessionSummary {
    SessionSummary {
        id: id.to_string(),
        title: title.to_string(),
        cwd: cwd.to_string(),
        fd_node: Some(config.name.clone()),
        fd_agent: agent.map(str::to_string),
        fd_updated_at: Some(acp_client::now_unix_seconds()),
    }
}

/// Sends one prompt and streams the projected events to the Hub as the agent
/// produces them, so thinking and tool calls show up while the turn is still
/// running. An agent-level prompt error becomes an error event and a failed
/// command so the Hub shows it. Report failures are remembered so the node's
/// exit status can flag a lost event without aborting the turn.
pub(crate) struct PromptContext {
    pub(crate) client: reqwest::Client,
    pub(crate) hub: String,
    pub(crate) node: String,
    pub(crate) key: KeyPair,
    pub(crate) decisions: DecisionTable,
}

fn report_events_now(ctx: &PromptContext, session_id: &str, events: &[SessionEventInput]) -> bool {
    let report = SessionEventReport {
        node_name: ctx.node.clone(),
        session_id: session_id.to_string(),
        events: events.to_vec(),
    };
    let url = format!("{}{NODE_EVENTS_PATH}", ctx.hub);
    match tokio::runtime::Handle::current()
        .block_on(async { post_signed(&ctx.client, &url, &report, &ctx.key).await })
    {
        Ok(()) => true,
        Err(error) => {
            tracing::warn!(%error, "event report failed; continuing");
            false
        }
    }
}

fn prompt_session(
    process: &mut acp_client::AcpProcess,
    session_id: &str,
    prompt: Vec<serde_json::Value>,
    hub_session_id: &str,
    ctx: &PromptContext,
) -> (Result<(), String>, bool) {
    let mut report_failed = false;
    let outcome = process.session_prompt_with_plan_and_content(
        session_id,
        prompt,
        &mut |event| {
            let item = SessionEventInput {
                kind: event.kind,
                body: event.body,
                tool_name: event.tool_name,
                tool_detail: event.tool_detail,
                fd_chat_session_id: hub_session_id.to_string(),
            };
            if !report_events_now(ctx, session_id, std::slice::from_ref(&item)) {
                report_failed = true;
            }
        },
        &mut |rpc_id, params| match ask_permission(ctx, session_id, hub_session_id, rpc_id, params)
        {
            Ok(option_id) => Some(serde_json::json!({
                "outcome": { "outcome": "selected", "optionId": option_id }
            })),
            Err(error) => {
                tracing::warn!(%error, "permission request failed; denying");
                Some(serde_json::json!({ "outcome": { "outcome": "cancelled" } }))
            }
        },
        &mut |update| {
            if let Some(entries) = acp::parse_plan_entries(update) {
                if let Err(error) = report_plan(ctx, session_id, hub_session_id, entries) {
                    tracing::warn!(%error, "plan report failed; continuing turn");
                }
            }
        },
    );
    let result = match outcome {
        Ok(response) => match response.error {
            Some(error) => {
                let item = SessionEventInput {
                    kind: "error".to_string(),
                    body: error.message.clone(),
                    tool_name: String::new(),
                    tool_detail: String::new(),
                    fd_chat_session_id: hub_session_id.to_string(),
                };
                if !report_events_now(ctx, session_id, std::slice::from_ref(&item)) {
                    report_failed = true;
                }
                Err(format!("session/prompt failed: {}", error.message))
            }
            None => Ok(()),
        },
        Err(error) => Err(format!("session/prompt failed: {error}")),
    };
    (result, report_failed)
}

/// Reports the agent's full plan snapshot to the Hub while the prompt turn is
/// still running. The prompt loop runs on the blocking pool, so waiting on the
/// HTTP call here is safe.
pub(crate) fn report_plan(
    ctx: &PromptContext,
    session_id: &str,
    hub_session_id: &str,
    entries: Vec<acp::PlanEntry>,
) -> Result<(), String> {
    let report = protocol::PlanReportRequest {
        node_name: ctx.node.clone(),
        session_id: session_id.to_string(),
        fd_chat_session_id: hub_session_id.to_string(),
        entries: entries
            .into_iter()
            .map(|entry| protocol::PlanReportEntry {
                content: entry.content,
                status: entry.status,
                priority: entry.priority,
            })
            .collect(),
    };
    let url = format!("{}{NODE_PLAN_PATH}", ctx.hub);
    let outcome = tokio::runtime::Handle::current()
        .block_on(async { post_signed(&ctx.client, &url, &report, &ctx.key).await });
    outcome.map(|_| ()).map_err(|error| error.to_string())
}

pub(crate) async fn report_events(
    client: &reqwest::Client,
    hub: &str,
    node: &str,
    key: &KeyPair,
    session_id: &str,
    events: &[SessionEventInput],
) -> Result<(), Box<dyn std::error::Error>> {
    let report = SessionEventReport {
        node_name: node.to_string(),
        session_id: session_id.to_string(),
        events: events.to_vec(),
    };
    post_signed(client, &format!("{hub}{NODE_EVENTS_PATH}"), &report, key).await?;
    Ok(())
}

pub(crate) async fn run_blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| format!("工作区准备任务失败：{error}"))
}

pub(crate) struct CommandOutcome {
    pub(crate) ok: bool,
    pub(crate) detail: String,
    pub(crate) fd_agent_session_id: Option<String>,
    pub(crate) fd_work_dir: Option<String>,
    pub(crate) fd_base_commit: Option<String>,
    pub(crate) fd_work_branch: Option<String>,
    pub(crate) events_failed: bool,
}

pub(crate) async fn execute_session_command(
    payload: &str,
    resuming: bool,
    config: &Config,
    client: &reqwest::Client,
    key: &KeyPair,
    sessions: &mut Vec<LiveSession>,
    decisions: &DecisionTable,
) -> Result<CommandOutcome, Box<dyn std::error::Error>> {
    let request: SessionCommand = serde_json::from_str(payload)?;
    let hub_session_id = request.session_id.clone();
    let agent_session_hint = if resuming {
        if request.fd_agent_session_id.is_empty() {
            request.session_id.clone()
        } else {
            request.fd_agent_session_id.clone()
        }
    } else {
        String::new()
    };

    // A follow-up for a session that already has a live agent process must
    // reuse that process instead of spawning another `session/resume`
    // connection. Otherwise every turn leaves one more agent process behind.
    let live_index = if resuming {
        let by_chat = sessions
            .iter()
            .position(|item| item.chat_id == hub_session_id);
        match by_chat {
            Some(index) => Some(index),
            None if !agent_session_hint.is_empty() => sessions
                .iter()
                .position(|item| item.summary.id == agent_session_hint),
            None => None,
        }
    } else {
        None
    };

    if let Some(index) = live_index {
        let mut live = sessions.remove(index);
        if live.process.has_exited() {
            return Err("agent process for this session has exited".into());
        }
        let ctx = prompt_context(client, config, key, decisions);
        let live_cwd = live.summary.cwd.clone();
        let prompt_blocks = prompt_content_blocks(
            Path::new(&live_cwd),
            &request.fd_message,
            &request.fd_attachments,
        )?;
        let live_models = live.models.clone();
        let live_model_option_id = live.model_option_id.clone();
        let result = run_prompt_blocking(
            live.process,
            prompt_blocks,
            hub_session_id.clone(),
            ctx,
            move |_process| {
                Ok(SessionSetup {
                    agent_session: agent_session_hint,
                    cwd: live_cwd,
                    models: live_models,
                    model_option_id: live_model_option_id,
                })
            },
        )
        .await;
        match result {
            Ok((process, setup, events_failed)) => {
                live.process = process;
                live.models = setup.models;
                live.model_option_id = setup.model_option_id;
                let agent_session = live.summary.id.clone();
                let work_dir = live.summary.cwd.clone();
                live.chat_id = hub_session_id.clone();
                live.summary.fd_updated_at = Some(acp_client::now_unix_seconds());
                let base_commit = live.base_commit.clone();
                let work_branch = live.work_branch.clone();
                sessions.push(live);
                return Ok(CommandOutcome {
                    ok: true,
                    detail: format!("会话 {} 已恢复（复用进程）", agent_session),
                    fd_agent_session_id: Some(agent_session),
                    fd_work_dir: Some(work_dir),
                    fd_base_commit: (!base_commit.is_empty()).then_some(base_commit),
                    fd_work_branch: (!work_branch.is_empty()).then_some(work_branch),
                    events_failed,
                });
            }
            Err(reason) => {
                return Ok(CommandOutcome {
                    ok: false,
                    detail: format!("session command failed: {reason}"),
                    fd_agent_session_id: None,
                    fd_work_dir: None,
                    fd_base_commit: None,
                    fd_work_branch: None,
                    events_failed: false,
                });
            }
        }
    }

    // Git clone/fetch can block on a slow or unreachable remote; run the
    // workspace preparation off the async runtime so the node keeps serving
    // heartbeats and other sessions while it waits.
    let prepared = {
        let request = request.clone();
        let config = config.clone();
        run_blocking(move || {
            let git = workspace::ProcessGitExec;
            workspace::prepare_workspace(&request, &config, &git)
        })
        .await?
    }?;
    if !prepared.base_commit.is_empty() {
        let detail = serde_json::json!({
            "work_dir": prepared.cwd.to_string_lossy(),
            "base_commit": prepared.base_commit.clone(),
            "work_branch": prepared.work_branch.clone(),
        })
        .to_string();
        let event = SessionEventInput {
            kind: "tool".to_string(),
            body: "工作区已准备".to_string(),
            tool_name: "fd.workdir".to_string(),
            tool_detail: detail,
            fd_chat_session_id: hub_session_id.clone(),
        };
        if let Err(error) =
            report_events(client, &config.hub, &config.name, key, "", &[event]).await
        {
            tracing::warn!(%error, "workdir report failed; continuing");
        }
    }
    let cwd_path = prepared.cwd;
    let (bin, args, agent) = agent_bin(client, &config.hub, &request.agent, key).await?;
    let env = session_env(&request, &config.base)?;
    let process = acp_client::AcpProcess::start_with_env(&bin, &args, &env, &cwd_path)?;
    let mcp_servers = request.fd_mcp_servers.clone();
    let message = request.fd_message.clone();
    let prompt_blocks = prompt_content_blocks(&cwd_path, &message, &request.fd_attachments)?;
    let ctx = prompt_context(client, config, key, decisions);
    let setup_cwd = cwd_path.to_string_lossy().to_string();
    let hint = agent_session_hint.clone();
    let meta = session_meta(&request);
    let model = effective_model(&request);
    let result = run_prompt_blocking(
        process,
        prompt_blocks,
        hub_session_id.clone(),
        ctx,
        move |process| {
            let response = if resuming && !hint.is_empty() {
                session_reply(
                    SESSION_RESUME,
                    process
                        .session_resume(&hint, &setup_cwd, meta.as_ref())
                        .map_err(|error| error.to_string())?,
                )
            } else {
                session_reply(
                    SESSION_NEW,
                    process
                        .session_new(&setup_cwd, &mcp_servers, meta.as_ref())
                        .map_err(|error| error.to_string())?,
                )
            }
            .map_err(|error| error.to_string())?;
            let agent_session = if resuming && !hint.is_empty() {
                hint
            } else {
                response
                    .result
                    .as_ref()
                    .and_then(|result| result.get("sessionId"))
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| "session/new did not return a sessionId".to_string())?
                    .to_string()
            };
            let (models, model_option_id) = session_model_meta(&response);
            if !model.is_empty() {
                if let Err(error) = apply_model_switch(
                    process,
                    &agent_session,
                    &model,
                    model_option_id.as_deref(),
                ) {
                    tracing::debug!(%error, %model, "agent did not accept the selected model; continuing");
                }
            }
            Ok(SessionSetup {
                agent_session,
                cwd: setup_cwd,
                models,
                model_option_id,
            })
        },
    )
    .await;

    match result {
        Ok((process, setup, events_failed)) => {
            let agent_session = setup.agent_session;
            let cwd = setup.cwd;
            let summary =
                session_summary(&agent_session, &request.title, &cwd, config, Some(&agent));
            let base_commit = prepared.base_commit.clone();
            let work_branch = prepared.work_branch.clone();
            sessions.push(LiveSession {
                summary: summary.clone(),
                process,
                chat_id: hub_session_id.clone(),
                base_commit: base_commit.clone(),
                work_branch: work_branch.clone(),
                models: setup.models,
                model_option_id: setup.model_option_id,
            });
            let verb = if resuming { "已恢复" } else { "已启动" };
            Ok(CommandOutcome {
                ok: true,
                detail: if resuming {
                    format!("会话 {} {verb}", agent_session)
                } else {
                    format!("会话 {} {verb}：{agent_session}", request.title)
                },
                fd_work_dir: Some(summary.cwd.clone()),
                fd_base_commit: (!base_commit.is_empty()).then_some(base_commit),
                fd_work_branch: (!work_branch.is_empty()).then_some(work_branch),
                fd_agent_session_id: Some(agent_session),
                events_failed,
            })
        }
        Err(reason) => Ok(CommandOutcome {
            ok: false,
            detail: format!("session command failed: {reason}"),
            fd_agent_session_id: None,
            fd_work_dir: None,
            fd_base_commit: None,
            fd_work_branch: None,
            events_failed: false,
        }),
    }
}

fn prompt_context(
    client: &reqwest::Client,
    config: &Config,
    key: &KeyPair,
    decisions: &DecisionTable,
) -> PromptContext {
    PromptContext {
        client: client.clone(),
        hub: config.hub.clone(),
        node: config.name.clone(),
        key: key.clone(),
        decisions: decisions.clone(),
    }
}

struct SessionSetup {
    agent_session: String,
    cwd: String,
    models: Vec<String>,
    model_option_id: Option<String>,
}

fn session_model_meta(response: &acp_client::RpcResponse) -> (Vec<String>, Option<String>) {
    let Some(result) = response.result.as_ref() else {
        return (Vec::new(), None);
    };
    let mut models = Vec::new();
    if let Some(available) = result
        .get("models")
        .and_then(|models| models.get("availableModels"))
        .and_then(serde_json::Value::as_array)
    {
        for item in available {
            if let Some(id) = item.get("modelId").and_then(serde_json::Value::as_str) {
                models.push(id.to_string());
            }
        }
    }
    let mut model_option_id = None;
    if let Some(options) = result
        .get("configOptions")
        .and_then(serde_json::Value::as_array)
    {
        for option in options {
            let id = option
                .get("id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let category = option
                .get("category")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let is_model = category == "model" || id.eq_ignore_ascii_case("model");
            if !is_model {
                continue;
            }
            if !id.is_empty() {
                model_option_id = Some(id.to_string());
            }
            if let Some(choices) = option.get("options").and_then(serde_json::Value::as_array) {
                for choice in choices {
                    if let Some(value) = choice.get("value").and_then(serde_json::Value::as_str) {
                        models.push(value.to_string());
                    }
                }
            }
        }
    }
    models.sort();
    models.dedup();
    (models, model_option_id)
}

pub(crate) fn apply_model_switch(
    process: &mut acp_client::AcpProcess,
    session_id: &str,
    model: &str,
    model_option_id: Option<&str>,
) -> Result<(), String> {
    let first_error = match process.session_set_model(session_id, model) {
        Ok(response) => match response.error {
            None => return Ok(()),
            Some(error) => error.message,
        },
        Err(error) => error.to_string(),
    };
    if let Some(config_id) = model_option_id {
        match process.session_set_config_option(session_id, config_id, model) {
            Ok(response) => match response.error {
                None => return Ok(()),
                Some(error) => {
                    return Err(if error.message.is_empty() {
                        first_error
                    } else {
                        error.message
                    });
                }
            },
            Err(error) => return Err(error.to_string()),
        }
    }
    Err(if first_error.is_empty() {
        "agent does not support model switching".to_string()
    } else {
        first_error
    })
}

fn hot_switch_model(live: &mut LiveSession, model: &str) -> Result<(), String> {
    if !live.models.is_empty() && !live.models.iter().any(|item| item == model) {
        return Err(format!("model {model} is not offered by the agent"));
    }
    apply_model_switch(
        &mut live.process,
        &live.summary.id,
        model,
        live.model_option_id.as_deref(),
    )
}

async fn run_prompt_blocking<Setup>(
    mut process: acp_client::AcpProcess,
    prompt: Vec<serde_json::Value>,
    hub_session_id: String,
    ctx: PromptContext,
    setup: Setup,
) -> Result<(acp_client::AcpProcess, SessionSetup, bool), String>
where
    Setup: FnOnce(&mut acp_client::AcpProcess) -> Result<SessionSetup, String> + Send + 'static,
{
    let blocking = tokio::task::spawn_blocking(move || {
        let setup = setup(&mut process)?;
        let mut events_failed = false;
        if !prompt.is_empty() {
            let (outcome, failed) = prompt_session(
                &mut process,
                &setup.agent_session,
                prompt,
                &hub_session_id,
                &ctx,
            );
            outcome?;
            events_failed = failed;
        }
        Ok((process, setup, events_failed))
    })
    .await;
    blocking.map_err(|error| format!("session task failed: {error}"))?
}

pub(crate) fn apply_permission_decision(
    payload: &str,
    decisions: &DecisionTable,
) -> Result<String, Box<dyn std::error::Error>> {
    let parsed: protocol::PermissionDecisionCommand = serde_json::from_str(payload)?;
    lock(decisions).insert(parsed.request_id.clone(), parsed.decision.clone());
    Ok(format!("权限决策 {} 已记录", parsed.decision))
}

fn apply_git_sync(payload: &str) -> Result<CommandOutcome, Box<dyn std::error::Error>> {
    let payload: GitCommandPayload = serde_json::from_str(payload)?;
    let detail = workspace::sync_branch(&payload, &workspace::ProcessGitExec)?;
    Ok(CommandOutcome {
        ok: true,
        detail,
        fd_agent_session_id: None,
        fd_work_dir: None,
        fd_base_commit: None,
        fd_work_branch: None,
        events_failed: false,
    })
}

fn git_command_outcome(detail: String) -> CommandOutcome {
    CommandOutcome {
        ok: true,
        detail,
        fd_agent_session_id: None,
        fd_work_dir: None,
        fd_base_commit: None,
        fd_work_branch: None,
        events_failed: false,
    }
}

fn apply_git_push_branch(payload: &str) -> Result<CommandOutcome, Box<dyn std::error::Error>> {
    let payload: GitCommandPayload = serde_json::from_str(payload)?;
    let detail = workspace::push_branch(&payload, &workspace::ProcessGitExec)?;
    Ok(git_command_outcome(detail))
}

fn apply_git_local_merge(payload: &str) -> Result<CommandOutcome, Box<dyn std::error::Error>> {
    let payload: GitCommandPayload = serde_json::from_str(payload)?;
    let detail = workspace::local_merge(&payload, &workspace::ProcessGitExec)?;
    Ok(git_command_outcome(detail))
}

fn apply_worktree_cleanup(
    payload: &str,
    config: &Config,
) -> Result<CommandOutcome, Box<dyn std::error::Error>> {
    let payload: GitCommandPayload = serde_json::from_str(payload)?;
    let detail = workspace::cleanup_worktree(
        &payload,
        payload.fd_force_cleanup,
        &config.work_dir,
        &workspace::ProcessGitExec,
    )?;
    Ok(git_command_outcome(detail))
}

/// Removes the session working directory and drops its live agent process.
/// The Hub already deleted the session row, so a missing directory is fine.
fn apply_session_cleanup(
    payload: &str,
    config: &Config,
    sessions: &mut Vec<LiveSession>,
) -> Result<CommandOutcome, Box<dyn std::error::Error>> {
    let payload: GitCommandPayload = serde_json::from_str(payload)?;
    let detail =
        workspace::cleanup_worktree(&payload, true, &config.work_dir, &workspace::ProcessGitExec)?;
    sessions.retain(|session| session.chat_id != payload.session_id);
    Ok(git_command_outcome(detail))
}

fn ask_permission(
    ctx: &PromptContext,
    session_id: &str,
    hub_session_id: &str,
    rpc_id: u64,
    params: &serde_json::Value,
) -> Result<String, Box<dyn std::error::Error>> {
    let request = protocol::PermissionRequest {
        request_id: format!("{session_id}:{rpc_id}"),
        title: permission_title(params),
        options: permission_options(params),
        fd_tool: params
            .get("toolCall")
            .and_then(|tc| tc.get("kind"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_string(),
        fd_session_id: hub_session_id.to_string(),
    };
    if request.options.is_empty() {
        return Err("permission request has no options".into());
    }
    let report = protocol::PermissionReport {
        node_name: ctx.node.clone(),
        request: request.clone(),
    };
    let url = format!("{}{NODE_PERMISSION_PATH}", ctx.hub);
    // prompt_session runs on the blocking pool, so this thread can wait for
    // the HTTP call without occupying a tokio worker.
    let bridge = tokio::runtime::Handle::current()
        .block_on(async { post_signed(&ctx.client, &url, &report, &ctx.key).await });
    bridge?;
    let kinds = option_kinds(params);
    let started = std::time::Instant::now();
    loop {
        if let Some(decision) = lock(&ctx.decisions).get(&request.request_id).cloned() {
            return Ok(if decision == protocol::DECISION_DENY {
                deny_pick(&request.options, &kinds)
            } else {
                allow_option(&request.options, &kinds)
            });
        }
        if started.elapsed() >= permission_wait_timeout() {
            return Ok(deny_pick(&request.options, &kinds));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

pub(crate) fn permission_title(params: &serde_json::Value) -> String {
    if let Some(title) = params.get("title").and_then(serde_json::Value::as_str) {
        return title.to_string();
    }
    let fallback = params
        .get("toolCall")
        .and_then(|tc| tc.get("title"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("权限确认");
    fallback.to_string()
}

pub(crate) fn option_id(opt: &serde_json::Value) -> Option<String> {
    if let Some(id) = opt.get("optionId").and_then(serde_json::Value::as_str) {
        return Some(id.to_string());
    }
    opt.get("id")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
}

pub(crate) fn permission_options(params: &serde_json::Value) -> Vec<String> {
    option_kinds(params).into_iter().map(|(id, _)| id).collect()
}

pub(crate) fn option_kinds(params: &serde_json::Value) -> Vec<(String, String)> {
    params
        .get("options")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|opt| {
            let id = option_id(opt)?;
            if id.is_empty() {
                return None;
            }
            let kind = opt
                .get("kind")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_string();
            Some((id, kind))
        })
        .collect()
}

pub(crate) fn permission_wait_timeout() -> Duration {
    std::env::var("FDNODE_PERMISSION_TIMEOUT_MS")
        .ok()
        .and_then(|raw| raw.parse::<u64>().ok())
        .map(Duration::from_millis)
        .unwrap_or(Duration::from_secs(120))
}

pub(crate) fn deny_option(options: &[String]) -> String {
    options
        .iter()
        .find(|id| id.contains("reject") || id.contains("deny"))
        .or_else(|| options.last())
        .cloned()
        .unwrap_or_default()
}

pub(crate) fn allow_option(options: &[String], kinds: &[(String, String)]) -> String {
    if let Some((id, _)) = kinds.iter().find(|(_, kind)| kind == "allow_once") {
        return id.clone();
    }
    options
        .iter()
        .find(|id| id.contains("allow"))
        .cloned()
        .or_else(|| options.first().cloned())
        .unwrap_or_default()
}

pub(crate) fn deny_pick(options: &[String], kinds: &[(String, String)]) -> String {
    if let Some((id, _)) = kinds.iter().find(|(_, kind)| kind.starts_with("reject")) {
        return id.clone();
    }
    deny_option(options)
}

/// Execute one Hub command on this node. A failure is reported back rather
async fn execute_switch_model_command(
    payload: &str,
    config: &Config,
    client: &reqwest::Client,
    key: &KeyPair,
    sessions: &mut Vec<LiveSession>,
    decisions: &DecisionTable,
) -> Result<CommandOutcome, Box<dyn std::error::Error>> {
    let mut request: SessionCommand = serde_json::from_str(payload)?;
    if request.fd_model.trim().is_empty() {
        return Err("switch_model requires fd_model".into());
    }
    let mut hot_error = String::new();
    let mut live_work_dir = String::new();
    if let Some(index) = sessions
        .iter()
        .position(|item| item.chat_id == request.session_id)
    {
        let mut live = sessions.remove(index);
        live_work_dir = live.summary.cwd.clone();
        if live.process.has_exited() {
            hot_error = "agent process for this session has exited".to_string();
        } else {
            match hot_switch_model(&mut live, &request.fd_model) {
                Ok(()) => {
                    let agent_session = live.summary.id.clone();
                    let work_dir = live.summary.cwd.clone();
                    live.summary.fd_updated_at = Some(acp_client::now_unix_seconds());
                    let base_commit = live.base_commit.clone();
                    let work_branch = live.work_branch.clone();
                    sessions.push(live);
                    return Ok(CommandOutcome {
                        ok: true,
                        detail: format!("模型已切换：{}", request.fd_model),
                        fd_agent_session_id: Some(agent_session),
                        fd_work_dir: Some(work_dir),
                        fd_base_commit: (!base_commit.is_empty()).then_some(base_commit),
                        fd_work_branch: (!work_branch.is_empty()).then_some(work_branch),
                        events_failed: false,
                    });
                }
                Err(reason) => {
                    hot_error = reason;
                    if request.fd_agent_session_id.is_empty() {
                        request.fd_agent_session_id = live.summary.id.clone();
                    }
                }
            }
        }
        // Dropping `live` here ends the old process before the restart path.
    }
    if request.fd_agent_session_id.trim().is_empty() {
        return Err(format!(
            "hot switch failed: {}; cannot resume without a session id",
            if hot_error.is_empty() {
                "agent process is not live"
            } else {
                hot_error.as_str()
            }
        )
        .into());
    }
    if request.fd_work_dir.trim().is_empty() && !live_work_dir.is_empty() {
        request.fd_work_dir = live_work_dir;
    }
    request.fd_message.clear();
    let fallback_payload = serde_json::to_string(&request)?;
    let mut outcome = execute_session_command(
        &fallback_payload,
        true,
        config,
        client,
        key,
        sessions,
        decisions,
    )
    .await?;
    if outcome.ok {
        outcome.detail = format!("模型已切换（重启恢复）：{}", request.fd_model);
    }
    Ok(outcome)
}

async fn execute_switch_agent_command(
    payload: &str,
    config: &Config,
    client: &reqwest::Client,
    key: &KeyPair,
    sessions: &mut Vec<LiveSession>,
    decisions: &DecisionTable,
) -> Result<CommandOutcome, Box<dyn std::error::Error>> {
    let mut request: SessionCommand = serde_json::from_str(payload)?;
    if request.agent.trim().is_empty() {
        return Err("switch_agent requires agent".into());
    }
    let old_index = sessions
        .iter()
        .position(|item| item.chat_id == request.session_id)
        .or_else(|| {
            if request.fd_agent_session_id.is_empty() {
                None
            } else {
                sessions
                    .iter()
                    .position(|item| item.summary.id == request.fd_agent_session_id)
            }
        });
    if request.fd_work_dir.trim().is_empty() {
        if let Some(index) = old_index {
            request.fd_work_dir = sessions
                .get(index)
                .map(|session| session.summary.cwd.clone())
                .unwrap_or_default();
        }
        if request.fd_work_dir.trim().is_empty() {
            return Err("switch_agent requires fd_work_dir".into());
        }
    }
    if let Some(index) = old_index {
        let old = sessions.remove(index);
        drop(old);
    }
    let payload = serde_json::to_string(&request)?;
    let mut outcome =
        execute_session_command(&payload, false, config, client, key, sessions, decisions).await?;
    if outcome.ok {
        outcome.detail = format!("已切换 agent：{}", request.agent);
    }
    Ok(outcome)
}

/// than aborting the node: the Hub shows what went wrong to the user.
pub(crate) async fn execute_command(
    command: &NodeCommand,
    config: &Config,
    client: &reqwest::Client,
    key: &KeyPair,
    sessions: &mut Vec<LiveSession>,
    decisions: &DecisionTable,
) -> CommandOutcome {
    // Each command names the operation it wanted, and its own failure prefix:
    // the boxed error is flattened below, so the prefix keeps the operation
    // visible next to the concrete cause.
    let (context, outcome) = match command.kind.as_str() {
        COMMAND_START_SESSION | COMMAND_RESUME_SESSION => (
            "session command failed",
            execute_session_command(
                &command.payload,
                command.kind == COMMAND_RESUME_SESSION,
                config,
                client,
                key,
                sessions,
                decisions,
            )
            .await,
        ),
        COMMAND_SWITCH_MODEL => (
            "switch model failed",
            execute_switch_model_command(
                &command.payload,
                config,
                client,
                key,
                sessions,
                decisions,
            )
            .await,
        ),
        COMMAND_SWITCH_AGENT => (
            "switch agent failed",
            execute_switch_agent_command(
                &command.payload,
                config,
                client,
                key,
                sessions,
                decisions,
            )
            .await,
        ),
        COMMAND_PERMISSION_DECISION => (
            "permission decision failed",
            apply_permission_decision(&command.payload, decisions).map(|detail| CommandOutcome {
                ok: true,
                detail,
                fd_agent_session_id: None,
                fd_work_dir: None,
                fd_base_commit: None,
                fd_work_branch: None,
                events_failed: false,
            }),
        ),
        COMMAND_GIT_SYNC => ("git sync failed", apply_git_sync(&command.payload)),
        COMMAND_GIT_PUSH_BRANCH => ("git push failed", apply_git_push_branch(&command.payload)),
        COMMAND_GIT_LOCAL_MERGE => (
            "git local merge failed",
            apply_git_local_merge(&command.payload),
        ),
        COMMAND_WORKTREE_CLEANUP => (
            "worktree cleanup failed",
            apply_worktree_cleanup(&command.payload, config),
        ),
        COMMAND_SESSION_CLEANUP => (
            "session cleanup failed",
            apply_session_cleanup(&command.payload, config, sessions),
        ),
        other => (
            "command failed",
            Err(format!("unknown command: {other}").into()),
        ),
    };
    match outcome {
        Ok(outcome) => outcome,
        Err(error) => CommandOutcome {
            ok: false,
            detail: format!("{context}: {error}"),
            fd_agent_session_id: None,
            fd_work_dir: None,
            fd_base_commit: None,
            fd_work_branch: None,
            events_failed: false,
        },
    }
}

/// Agent processes can exit on their own and the Hub only tracks sessions, so
/// exited ones are dropped here: Drop reaps the child and frees its queues.
pub(crate) fn reap_sessions(sessions: &mut Vec<LiveSession>) {
    sessions.retain_mut(|session| !session.process.has_exited());
}
