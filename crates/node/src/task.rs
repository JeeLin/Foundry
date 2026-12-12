//! Node-side task execution in an isolated worktree directory.
//!
//! The Hub owns scheduling and supplies the binding cwd plus the session
//! identity. The node derives a session-owned worktree, refuses any path
//! outside the binding root, writes the profile skeleton, opens one ACP
//! session in the worktree, prompts it, and reports a compact text result.
//! Permission confirmation remains local to the node; no fs or terminal host
//! capability is handed to the agent.

use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

use protocol::vocabulary::TaskState;
use protocol::{now_millis, TaskAssignRequest, TaskStateReportPacket};

use crate::materialize;
use crate::session::SessionManager;
use crate::NodeError;

/// Deterministic process boundary around ACP session lifecycle calls.
///
/// The production implementation delegates to [`SessionManager`]. Tests use a
/// fake so no real agent process is spawned.
pub trait TaskExecutor {
    fn start(
        &mut self,
        sessions: &mut SessionManager,
        session_id: &str,
        cwd: &str,
        agent_bin: &str,
    ) -> Result<(), NodeError>;
    fn prompt(
        &mut self,
        sessions: &mut SessionManager,
        session_id: &str,
        text: &str,
    ) -> Result<String, NodeError>;
    fn finish(&mut self, sessions: &mut SessionManager, session_id: &str) -> Result<(), NodeError>;
}

/// Production [`TaskExecutor`]: delegate each step to the existing session
/// manager without widening the agent's capabilities.
#[derive(Debug, Default)]
pub struct SessionTaskExecutor;

impl TaskExecutor for SessionTaskExecutor {
    fn start(
        &mut self,
        sessions: &mut SessionManager,
        session_id: &str,
        cwd: &str,
        agent_bin: &str,
    ) -> Result<(), NodeError> {
        sessions
            .new_session(session_id.to_owned(), cwd.to_owned(), agent_bin.to_owned())
            .map(|_| ())
            .map_err(|error| NodeError::Task(format!("任务会话启动失败：{error}")))
    }

    fn prompt(
        &mut self,
        sessions: &mut SessionManager,
        session_id: &str,
        text: &str,
    ) -> Result<String, NodeError> {
        sessions
            .prompt(session_id, text)
            .map_err(|error| NodeError::Task(format!("任务会话提示失败：{error}")))?;
        Ok(collect_agent_text(sessions, session_id))
    }

    fn finish(&mut self, sessions: &mut SessionManager, session_id: &str) -> Result<(), NodeError> {
        sessions
            .close(session_id)
            .map_err(|error| NodeError::Task(format!("任务会话关闭失败：{error}")))
    }
}

/// Serializer injection point. Production uses `serde_json`; tests inject a
/// failing serializer to verify the readable JSON-failure report.
type Serializer = fn(&serde_json::Value) -> Result<String, serde_json::Error>;

fn default_output_serializer(value: &serde_json::Value) -> Result<String, serde_json::Error> {
    serde_json::to_string(value)
}

fn default_profile_serializer(value: &serde_json::Value) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(value)
}

/// Minimal profile skeleton shared with the materialize step.
///
/// Execution only stamps the immutable session identity; materialization
/// (wired into `execute_session`) fills `profile_id` in the same file
/// while keeping the same file shape.
pub fn profile_skeleton(session_id: &str, agent_id: &str) -> serde_json::Value {
    serde_json::json!({
        "session_id": session_id,
        "agent_id": agent_id,
        "profile_id": null,
    })
}

/// Executes assigned tasks and remembers one report per execution id so a
/// redelivered Hub frame replays the original result instead of re-running the
/// agent.
pub struct TaskRunner<E> {
    executor: E,
    completed: HashMap<String, TaskStateReportPacket>,
    serializer: Serializer,
    profile_serializer: Serializer,
    failure: Option<fn() -> Option<NodeError>>,
}

impl<E> TaskRunner<E> {
    pub fn new(executor: E) -> Self {
        Self::with_completed(executor, HashMap::new())
    }

    pub fn with_completed(executor: E, completed: HashMap<String, TaskStateReportPacket>) -> Self {
        Self {
            executor,
            completed,
            serializer: default_output_serializer,
            profile_serializer: default_profile_serializer,
            failure: None,
        }
    }

    /// Inject the output serializer. Intended for tests; report errors stay
    /// readable in production because the default serializer never changes.
    pub fn with_serializer(mut self, serializer: Serializer) -> Self {
        self.serializer = serializer;
        self
    }

    /// Inject the profile serializer. Intended for tests; production always
    /// emits a fixed, serializable skeleton.
    pub fn with_profile_serializer(mut self, serializer: Serializer) -> Self {
        self.profile_serializer = serializer;
        self
    }

    /// Inject a deterministic runner-level failure. Test-only contract: the
    /// hook is never installed in production, so the injected error is always
    /// reported through the same failure-report path as a real runner error.
    pub fn with_failure(mut self, failure: fn() -> Option<NodeError>) -> Self {
        self.failure = Some(failure);
        self
    }

    /// Hand the remembered reports back to the caller so one runner can be
    /// kept alive across Hub frames without owning the session manager.
    pub fn into_completed(self) -> HashMap<String, TaskStateReportPacket> {
        self.completed
    }
}

impl<E: TaskExecutor> TaskRunner<E> {
    pub fn run(
        &mut self,
        sessions: &mut SessionManager,
        request: &TaskAssignRequest,
        trusted_node_id: &str,
    ) -> Result<TaskStateReportPacket, NodeError> {
        if let Some(report) = self.completed.get(&request.execution_id) {
            return Ok(report.clone());
        }
        if let Some(failure) = self.failure {
            if let Some(error) = failure() {
                return Err(error);
            }
        }
        let report = self.execute(sessions, request, trusted_node_id)?;
        self.completed
            .insert(request.execution_id.clone(), report.clone());
        Ok(report)
    }

    fn execute(
        &mut self,
        sessions: &mut SessionManager,
        request: &TaskAssignRequest,
        trusted_node_id: &str,
    ) -> Result<TaskStateReportPacket, NodeError> {
        let identity_probe = TaskStateReportPacket {
            execution_id: request.execution_id.clone(),
            task_id: request.task_id.clone(),
            node_id: request.node_id.clone(),
            state: TaskState::Review,
            reason: None,
            output_json: None,
            finished_at: None,
        };
        if !identity_probe.node_id_matches(trusted_node_id) {
            return failure_report(
                request,
                trusted_node_id,
                "任务指派的 node_id 与本机身份不一致",
            );
        }

        let session_id = request.task_id.as_str();
        let worktree = match resolve_session_worktree(&request.cwd, session_id) {
            Ok(path) => path,
            Err(error) => return failure_report(request, trusted_node_id, &error.to_string()),
        };
        let outcome =
            self.execute_session(sessions, request, trusted_node_id, session_id, &worktree);
        let cleanup_error = materialize::cleanup_session(Path::new(&request.cwd), session_id)
            .map_err(|error| NodeError::Task(format!("worktree 清理失败：{error}")))
            .err();
        let report = match outcome {
            Ok(report) => match cleanup_error {
                None => report,
                Some(error) => {
                    // Successful work stays successful when only worktree
                    // cleanup fails; surface the warning inside the output
                    // summary instead of discarding the agent result.
                    let mut report = report;
                    let warning = error.to_string();
                    // Place the warning inside the output object when the
                    // payload is a JSON object; otherwise (non-JSON output,
                    // a non-object payload, or a failed re-serialization) it
                    // rides the reason instead of vanishing. Success reports
                    // carry `reason: None` by construction, so the fallback
                    // never discards an existing reason.
                    let mut warning_placed = false;
                    if let Some(output_json) = report.output_json.as_deref() {
                        if let Ok(mut value) =
                            serde_json::from_str::<serde_json::Value>(output_json)
                        {
                            if let Some(object) = value.as_object_mut() {
                                object.insert(
                                    "fd_cleanup_warning".to_owned(),
                                    serde_json::json!(warning.clone()),
                                );
                                if let Ok(serialized) = (self.serializer)(&value) {
                                    // Only accept the re-serialized payload
                                    // when it still carries the warning key;
                                    // a serializer returning other JSON (or a
                                    // non-object) must not silently drop it.
                                    if serde_json::from_str::<serde_json::Value>(&serialized)
                                        .map(|v| {
                                            v.as_object().is_some_and(|o| {
                                                o.contains_key("fd_cleanup_warning")
                                            })
                                        })
                                        .unwrap_or_default()
                                    {
                                        report.output_json = Some(serialized);
                                        warning_placed = true;
                                    }
                                }
                            }
                        }
                    }
                    if !warning_placed {
                        report.reason = Some(format!("fd_cleanup_warning: {warning}"));
                    }
                    report
                }
            },
            Err(outcome_error) => {
                let reason = match cleanup_error {
                    None => outcome_error.message.clone(),
                    Some(cleanup_error) => {
                        format!("{}；{cleanup_error}", outcome_error.message)
                    }
                };
                let mut report = failure_report(request, trusted_node_id, &reason)?;
                if let Some(output_json) = outcome_error.output_json {
                    report.output_json = Some(output_json);
                }
                report
            }
        };
        Ok(report)
    }

    fn execute_session(
        &mut self,
        sessions: &mut SessionManager,
        request: &TaskAssignRequest,
        trusted_node_id: &str,
        session_id: &str,
        worktree: &Path,
    ) -> Result<TaskStateReportPacket, SessionOutcomeError> {
        write_profile_skeleton(
            worktree,
            session_id,
            &request.agent_id,
            self.profile_serializer,
        )
        .map_err(SessionOutcomeError::without_output)?;
        let snapshot = build_profile_snapshot(request, session_id);
        let materialization = materialize::materialize(Path::new(&request.cwd), &snapshot)
            .map_err(|error| {
                SessionOutcomeError::without_output(NodeError::Task(format!(
                    "工作目录物化失败：{error}"
                )))
            })?;
        let traces = materialize::run_pre_actions(
            Path::new(&request.cwd),
            &snapshot,
            &materialize::ProcessCommandRunner,
        );
        let trace_output_json = pre_action_output_json(
            &materialization,
            &traces,
            &snapshot.credentials,
            self.serializer,
        )
        .map_err(|error| {
            SessionOutcomeError::without_output(NodeError::Task(format!(
                "预动作轨迹序列化失败：{error}"
            )))
        })?;
        if !materialize::pre_actions_succeeded(&traces) {
            let failed = traces
                .iter()
                .find(|trace| trace.status != materialize::PreActionStatus::Accepted)
                .map(|trace| {
                    format!(
                        "{}：{}",
                        trace.command,
                        redact_trace_text(
                            trace.reason.as_deref().unwrap_or("启动前动作被拒绝"),
                            &snapshot.credentials
                        )
                    )
                })
                .unwrap_or_else(|| "启动前动作被拒绝".to_owned());
            return Err(SessionOutcomeError {
                message: format!("启动前动作失败：{failed}"),
                output_json: trace_output_json,
            });
        }
        let worktree_cwd = worktree.to_string_lossy().into_owned();
        if let Err(error) =
            self.executor
                .start(sessions, session_id, &worktree_cwd, &request.agent_id)
        {
            return Err(SessionOutcomeError {
                message: error.to_string(),
                output_json: trace_output_json,
            });
        }

        let prompt = composed_prompt(request, materialization.entry_hint.as_deref());
        let prompt_result = self.executor.prompt(sessions, session_id, &prompt);
        let close_result = self.executor.finish(sessions, session_id);
        let output = match prompt_result {
            Ok(output) => output,
            Err(error) => {
                let reason = match close_result {
                    Ok(()) => error.to_string(),
                    Err(close_error) => format!("{}；关闭任务会话失败：{close_error}", error),
                };
                return Err(with_output_json(NodeError::Task(reason), trace_output_json));
            }
        };
        if let Err(error) = close_result {
            return Err(SessionOutcomeError {
                message: error.to_string(),
                output_json: trace_output_json,
            });
        }

        let summary = serde_json::json!({
            "text": output,
            "source": "agent_message_chunk",
            "fd_materialization_state": materialization.state.as_str(),
            "fd_materialization_message": materialization.message,
            "fd_entry_hint": materialization.entry_hint,
            "fd_pre_actions": traces
                .iter()
                .map(|trace| {
                    serde_json::json!({
                        "fd_pre_action_command": redact_trace_text(&trace.command, &snapshot.credentials),
                        "fd_pre_action_status": trace.status.as_str(),
                        "fd_pre_action_reason": trace.reason.as_ref().map(|reason| redact_trace_text(reason, &snapshot.credentials)),
                        "fd_pre_action_exit_code": trace.exit_code,
                        "fd_pre_action_duration_ms": trace.duration_ms,
                    })
                })
                .collect::<Vec<_>>(),
        });
        let output_json = (self.serializer)(&summary).map_err(|error| {
            SessionOutcomeError::without_output(NodeError::Task(format!(
                "任务产出摘要序列化失败：{error}"
            )))
        })?;
        Ok(TaskStateReportPacket {
            execution_id: request.execution_id.clone(),
            task_id: request.task_id.clone(),
            node_id: trusted_node_id.to_owned(),
            state: TaskState::Review,
            reason: None,
            output_json: Some(output_json),
            finished_at: Some(now_millis().map_err(|error| {
                SessionOutcomeError::without_output(NodeError::Task(format!(
                    "任务完成时间读取失败：{error}"
                )))
            })?),
        })
    }
}

struct SessionOutcomeError {
    message: String,
    output_json: Option<String>,
}

impl SessionOutcomeError {
    fn without_output(error: NodeError) -> Self {
        Self {
            message: error.to_string(),
            output_json: None,
        }
    }
}

/// Run one assigned task through a runner. The trusted node id comes from the
/// connection's signed hello, never from the task assign frame.
pub fn run_assigned<E: TaskExecutor>(
    runner: &mut TaskRunner<E>,
    sessions: &mut SessionManager,
    request: &TaskAssignRequest,
    trusted_node_id: &str,
) -> Result<TaskStateReportPacket, NodeError> {
    runner.run(sessions, request, trusted_node_id)
}

/// Build a failure report with a readable Chinese reason and no output payload.
/// A clock failure propagates as `NodeError` instead of silently dropping
/// `finished_at` (same policy as every other `now_millis()` call site).
pub fn failure_report(
    request: &TaskAssignRequest,
    trusted_node_id: &str,
    reason: &str,
) -> Result<TaskStateReportPacket, NodeError> {
    Ok(TaskStateReportPacket {
        execution_id: request.execution_id.clone(),
        task_id: request.task_id.clone(),
        node_id: trusted_node_id.to_owned(),
        state: TaskState::Failed,
        reason: Some(non_empty_reason(reason)),
        output_json: None,
        finished_at: Some(
            now_millis()
                .map_err(|error| NodeError::Task(format!("任务失败时间读取失败：{error}")))?,
        ),
    })
}

fn non_empty_reason(reason: &str) -> String {
    if reason.trim().is_empty() {
        "任务执行失败（未提供原因）".to_owned()
    } else {
        reason.to_owned()
    }
}

/// Build the profile snapshot available on the node side. The node does not
/// hold Hub storage, so profile expansion arrives in the Hub frame fields;
/// the workspace-config declaration is resolved from the compiled manifest.
fn build_profile_snapshot(
    request: &TaskAssignRequest,
    session_id: &str,
) -> materialize::ProfileSnapshot {
    materialize::ProfileSnapshot {
        session_id: session_id.to_owned(),
        profile_id: request.fd_profile_id.clone().unwrap_or_default(),
        agent_id: request.agent_id.clone(),
        credentials: request
            .fd_credentials
            .iter()
            .map(|credential| materialize::Credential {
                credential_id: credential.credential_id.clone(),
                secret: credential.secret.clone(),
            })
            .collect(),
        skills: request
            .fd_skills
            .iter()
            .map(|skill| materialize::SkillSpec {
                skill_id: skill.skill_id.clone(),
                files: vec![materialize::SkillFile {
                    path: skill.path.clone(),
                    content: skill.content.clone(),
                }],
            })
            .collect(),
        mcps: request
            .fd_mcps
            .iter()
            .map(|mcp| materialize::McpSpec {
                mcp_id: mcp.mcp_id.clone(),
                name: mcp.name.clone(),
                transport: mcp.transport.clone(),
                command: mcp.command.clone(),
                args_json: mcp.args_json.clone(),
                url: mcp.url.clone(),
                env_json: mcp.env_json.clone(),
            })
            .collect(),
        workspace_config: crate::workspace_config_for_bin(&request.agent_id),
        pre_actions_json: request.fd_pre_actions_json.clone(),
        verification: materialize::Verification::Unverified,
    }
}

/// Completion criteria are descriptive prompt text only. The node never
/// claims to have machine-verified them.
///
/// The materialized `entry_hint` is also prompt text only: the ACP session
/// spawn path passes no `argv` (it spawns the bare agent binary), and the
/// `session/new` request carries no meta the agent could consume, so an
/// `Arg` hint such as `--config <dir>` reaches the agent as words in the
/// prompt, never as a launch argument.
fn composed_prompt(request: &TaskAssignRequest, entry_hint: Option<&str>) -> String {
    let mut parts = vec![request.prompt.clone()];
    if let Some(entry_hint) = entry_hint.filter(|hint| !hint.trim().is_empty()) {
        parts.push(format!("配置与技能已放置在工作目录，请先读：{entry_hint}"));
    }
    if let Some(criteria) = &request.done_when_criteria {
        parts.push(format!("完成判据（仅描述，非机器判定）：{criteria}"));
    }
    if !request.done_when_description.trim().is_empty() {
        parts.push(format!("完成说明：{}", request.done_when_description));
    }
    if request.needs_human_acceptance {
        parts.push("需人工验收".to_owned());
    }
    parts.join("\n")
}

fn pre_action_output_json(
    materialization: &materialize::MaterializationReport,
    traces: &[materialize::PreActionTrace],
    credentials: &[materialize::Credential],
    serializer: Serializer,
) -> Result<Option<String>, serde_json::Error> {
    if traces.is_empty() {
        return Ok(None);
    }
    let pre_actions = traces
        .iter()
        .map(|trace| {
            serde_json::json!({
                "fd_pre_action_command": redact_trace_text(&trace.command, credentials),
                "fd_pre_action_status": trace.status.as_str(),
                "fd_pre_action_reason":
                    trace.reason.as_ref().map(|reason| redact_trace_text(reason, credentials)),
                "fd_pre_action_exit_code": trace.exit_code,
                "fd_pre_action_duration_ms": trace.duration_ms,
            })
        })
        .collect::<Vec<_>>();
    let summary = serde_json::json!({
        "fd_materialization_state": materialization.state.as_str(),
        "fd_materialization_message": materialization.message,
        "fd_entry_hint": materialization.entry_hint,
        "fd_pre_actions": pre_actions,
    });
    Ok(Some(serializer(&summary)?))
}

fn redact_trace_text(text: &str, credentials: &[materialize::Credential]) -> String {
    materialize::redact_secrets(text, credentials)
}

fn with_output_json(error: NodeError, output_json: Option<String>) -> SessionOutcomeError {
    SessionOutcomeError {
        message: error.to_string(),
        output_json,
    }
}

/// Build the fixed session-owned worktree path and keep the existing boundary
/// checks. The Hub's `worktree_path` field is not trusted as the directory
/// name; only the session identity may choose the `fd-*` leaf.
fn resolve_session_worktree(cwd: &str, session_id: &str) -> Result<PathBuf, NodeError> {
    validate_session_id(session_id)?;
    let relative = Path::new(materialize::WORKTREE_DIR)
        .join(format!("{}{session_id}", materialize::WORKTREE_LEAF_PREFIX));
    resolve_worktree(cwd, &relative.to_string_lossy())
}

fn validate_session_id(session_id: &str) -> Result<(), NodeError> {
    if session_id.trim().is_empty() {
        return Err(NodeError::Task("session_id 不能为空".to_owned()));
    }
    let path = Path::new(session_id);
    reject_parent_components(path, "session_id")?;
    reject_backslash_traversal(path, "session_id")?;
    if path.is_absolute() || has_windows_drive(path) {
        return Err(NodeError::Task("session_id 不能是绝对路径".to_owned()));
    }
    let mut components = path.components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => Ok(()),
        _ => Err(NodeError::Task("session_id 必须是单层目录名".to_owned())),
    }
}

/// Write the unbound profile skeleton before ACP startup. The materialize
/// step (see `execute_session`) fills `profile_id` in the same file;
/// execution never invents a profile binding.
fn write_profile_skeleton(
    worktree: &Path,
    session_id: &str,
    agent_id: &str,
    serializer: Serializer,
) -> Result<(), NodeError> {
    let foundry = worktree.join(materialize::FOUNDRY_DIR);
    fs::create_dir_all(&foundry).map_err(|error| {
        NodeError::Task(format!(
            "{} 目录创建失败：{error}",
            materialize::PROFILE_BASENAME
        ))
    })?;
    let content = serializer(&profile_skeleton(session_id, agent_id)).map_err(|error| {
        NodeError::Task(format!(
            "{} 序列化失败：{error}",
            materialize::PROFILE_BASENAME
        ))
    })?;
    fs::write(foundry.join(materialize::PROFILE_BASENAME), content).map_err(|error| {
        NodeError::Task(format!(
            "{} 骨架写入失败：{error}",
            materialize::PROFILE_BASENAME
        ))
    })
}

/// Resolve an absolute worktree path under cwd, or a relative path against
/// cwd. Reject `..`, Windows drive/UNC escapes and resolved symlink escapes.
fn resolve_worktree(cwd: &str, worktree_path: &str) -> Result<PathBuf, NodeError> {
    let root_input = Path::new(cwd);
    reject_parent_components(root_input, "cwd")?;
    reject_backslash_traversal(root_input, "cwd")?;

    let candidate_input = Path::new(worktree_path);
    reject_parent_components(candidate_input, "worktree_path")?;
    reject_backslash_traversal(candidate_input, "worktree_path")?;

    let root = fs::canonicalize(root_input)
        .map_err(|error| NodeError::Task(format!("绑定工作目录无法解析：{error}")))?;
    let candidate = if candidate_input.is_absolute() || has_windows_drive(candidate_input) {
        candidate_input.to_path_buf()
    } else {
        root.join(candidate_input)
    };
    // The root is canonicalized but an absolute candidate may not be (macOS
    // `/var` temp dirs, Windows verbatim prefixes): resolve the candidate's
    // existing prefix first so the boundary comparison is apples-to-apples.
    // Nothing is created yet, so an outside candidate is still rejected
    // before any directory creation.
    let normalized = materialize::canonicalize_existing_prefix(&candidate);
    reject_outside(&root, &normalized, "worktree_path 越出绑定 cwd")?;
    fs::create_dir_all(&candidate)
        .map_err(|error| NodeError::Task(format!("worktree 目录创建失败：{error}")))?;
    let resolved = fs::canonicalize(&candidate)
        .map_err(|error| NodeError::Task(format!("worktree 目录解析失败：{error}")))?;
    reject_outside(
        &root,
        &resolved,
        "worktree_path 解析后越出绑定 cwd（可能经过软链接）",
    )?;
    if resolved == root {
        return Err(NodeError::Task(
            "worktree_path 不能等于绑定 cwd，必须使用独立子目录".to_owned(),
        ));
    }
    Ok(resolved)
}

fn reject_parent_components(path: &Path, field: &str) -> Result<(), NodeError> {
    if path.components().any(|part| part == Component::ParentDir) {
        return Err(NodeError::Task(format!("{field} 含 .. 路径段，拒绝执行")));
    }
    Ok(())
}

fn reject_backslash_traversal(path: &Path, field: &str) -> Result<(), NodeError> {
    for part in path.to_string_lossy().split('\\') {
        if part == ".." {
            return Err(NodeError::Task(format!(
                "{field} 含 Windows 风格 .. 路径段，拒绝执行"
            )));
        }
    }
    Ok(())
}

fn has_windows_drive(path: &Path) -> bool {
    let text = path.to_string_lossy();
    let mut chars = text.chars();
    matches!(
        (chars.next(), chars.next()),
        (Some(drive), Some(':')) if drive.is_ascii_alphabetic()
    )
}

fn reject_outside(root: &Path, candidate: &Path, reason: &str) -> Result<(), NodeError> {
    if candidate.starts_with(root) {
        Ok(())
    } else {
        Err(NodeError::Task(reason.to_owned()))
    }
}

/// Extract only agent text chunks from projected session events. Tool calls,
/// unknown events, user messages and private ACP history are never replayed.
fn collect_agent_text(sessions: &mut SessionManager, session_id: &str) -> String {
    let mut parts = Vec::new();
    for command in sessions.take_events_for_session(session_id) {
        if let protocol::Command::SessionEvent {
            kind, payload_json, ..
        } = command
        {
            if kind == "text" {
                if let Some(text) = agent_text_from_payload(&payload_json) {
                    parts.push(text);
                }
            }
        }
    }
    parts.join("")
}

fn agent_text_from_payload(payload_json: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(payload_json).ok()?;
    if value.get("sessionUpdate")?.as_str()? != "agent_message_chunk" {
        return None;
    }
    if let Some(text) = value.get("text").and_then(|text| text.as_str()) {
        return Some(text.to_owned());
    }
    value
        .get("content")?
        .get("text")?
        .as_str()
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

    static NEXT_TMP: AtomicU64 = AtomicU64::new(0);

    const TASK_AGENT_INIT_RESULT: &str = r#"{"protocolVersion":1,"agentCapabilities":{"loadSession":false,"promptCapabilities":{},"sessionCapabilities":{},"mcpCapabilities":{},"auth":{}},"authMethods":[],"agentInfo":null,"_meta":null}"#;

    #[cfg(unix)]
    fn make_task_agent(tmp: &TaskTmp) -> String {
        let path = tmp.dir.join("task-agent");
        let body = format!(
            r#"#!/bin/sh
while IFS= read -r line; do
  case "$line" in
    *'"id":1'*) printf '%s\n' '{{"jsonrpc":"2.0","id":1,"result":{TASK_AGENT_INIT_RESULT}}}' ;;
    *'"method":"session/new"'*) printf '%s\n' '{{"jsonrpc":"2.0","id":2,"result":{{"sessionId":"agent-task"}}}}' ;;
    *'"session/prompt"'*)
      printf '%s\n' '{{"jsonrpc":"2.0","method":"session_notification","params":{{"sessionId":"agent-task","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"production executor output"}}}}}}}}'
      printf '%s\n' '{{"jsonrpc":"2.0","id":3,"result":{{"stopReason":"end_turn"}}}}'
      ;;
  esac
done
"#
        );
        fs::write(&path, body).expect("write task agent script");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut permissions = fs::metadata(&path)
                .expect("task agent metadata")
                .permissions();
            permissions.set_mode(0o755);
            fs::set_permissions(&path, permissions).expect("set task agent permissions");
        }
        path.to_string_lossy().into_owned()
    }

    struct TaskTmp {
        dir: PathBuf,
    }

    impl TaskTmp {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "fdnode-task-{}-{}",
                std::process::id(),
                NEXT_TMP.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&dir).expect("create task temp root");
            Self { dir }
        }

        fn path(&self) -> String {
            self.dir.to_string_lossy().into_owned()
        }
    }

    impl Drop for TaskTmp {
        fn drop(&mut self) {
            if self.dir.exists() {
                fs::remove_dir_all(&self.dir).expect("remove task temp root");
            }
        }
    }

    #[derive(Clone, Default)]
    struct Calls {
        starts: Rc<RefCell<Vec<(String, String, String)>>>,
        prompts: Rc<RefCell<Vec<(String, String)>>>,
        finishes: Rc<RefCell<Vec<String>>>,
        profiles: Rc<RefCell<Vec<serde_json::Value>>>,
    }

    impl Calls {
        fn counts(&self) -> (usize, usize, usize) {
            (
                self.starts.borrow().len(),
                self.prompts.borrow().len(),
                self.finishes.borrow().len(),
            )
        }
    }

    struct FakeExecutor {
        calls: Calls,
        start_error: Option<String>,
        prompt_error: Option<String>,
        finish_error: Option<String>,
        break_cleanup: bool,
        output: String,
    }

    impl FakeExecutor {
        fn new() -> Self {
            Self {
                calls: Calls::default(),
                start_error: None,
                prompt_error: None,
                finish_error: None,
                break_cleanup: false,
                output: "agent output".to_owned(),
            }
        }
    }

    impl TaskExecutor for FakeExecutor {
        fn start(
            &mut self,
            _sessions: &mut SessionManager,
            session_id: &str,
            cwd: &str,
            agent_bin: &str,
        ) -> Result<(), NodeError> {
            let profile_path = Path::new(cwd).join(materialize::PROFILE_FILE);
            let profile_text =
                fs::read_to_string(profile_path).expect("profile skeleton exists before ACP start");
            let profile = serde_json::from_str(&profile_text).expect("profile skeleton is JSON");
            self.calls.profiles.borrow_mut().push(profile);
            self.calls.starts.borrow_mut().push((
                session_id.to_owned(),
                cwd.to_owned(),
                agent_bin.to_owned(),
            ));
            match &self.start_error {
                Some(reason) => Err(NodeError::Task(format!("任务会话启动失败：{reason}"))),
                None => Ok(()),
            }
        }

        fn prompt(
            &mut self,
            _sessions: &mut SessionManager,
            session_id: &str,
            text: &str,
        ) -> Result<String, NodeError> {
            self.calls
                .prompts
                .borrow_mut()
                .push((session_id.to_owned(), text.to_owned()));
            match &self.prompt_error {
                Some(reason) => Err(NodeError::Task(format!("任务会话提示失败：{reason}"))),
                None => Ok(self.output.clone()),
            }
        }

        fn finish(
            &mut self,
            _sessions: &mut SessionManager,
            session_id: &str,
        ) -> Result<(), NodeError> {
            self.calls.finishes.borrow_mut().push(session_id.to_owned());
            if self.break_cleanup {
                let cwd = self
                    .calls
                    .starts
                    .borrow()
                    .first()
                    .expect("start cwd recorded")
                    .1
                    .clone();
                let worktree = PathBuf::from(cwd);
                fs::remove_dir_all(&worktree).expect("break cleanup worktree");
                fs::write(&worktree, "not a directory").expect("replace worktree with file");
            }
            match &self.finish_error {
                Some(reason) => Err(NodeError::Task(format!("任务会话关闭失败：{reason}"))),
                None => Ok(()),
            }
        }
    }

    fn failing_serializer_error(_: &serde_json::Value) -> Result<String, serde_json::Error> {
        Err(serde_json::from_str::<serde_json::Value>("{").expect_err("invalid JSON fixture"))
    }

    fn request(cwd: &str, worktree_path: &str) -> TaskAssignRequest {
        TaskAssignRequest {
            execution_id: "exec-fd-session-1024".to_owned(),
            task_id: "fd-session-1024".to_owned(),
            project_id: "proj-1".to_owned(),
            node_id: "node-1".to_owned(),
            agent_id: "dsh".to_owned(),
            cwd: cwd.to_owned(),
            worktree_path: worktree_path.to_owned(),
            prompt: "implement the feature".to_owned(),
            done_when_criteria: Some("tests pass".to_owned()),
            done_when_description: "all checks green".to_owned(),
            needs_human_acceptance: true,
            fd_profile_id: None,
            fd_credentials: Vec::new(),
            fd_skills: Vec::new(),
            fd_mcps: Vec::new(),
            fd_pre_actions_json: None,
        }
    }

    fn run(executor: FakeExecutor, request: &TaskAssignRequest) -> (TaskStateReportPacket, Calls) {
        let calls = executor.calls.clone();
        let mut runner = TaskRunner::new(executor);
        let mut sessions = SessionManager::new();
        let report = runner
            .run(&mut sessions, request, "node-1")
            .expect("task report");
        (report, calls)
    }

    #[test]
    fn resolve_worktree_accepts_relative_and_absolute_child_paths() {
        let tmp = TaskTmp::new();
        let root = tmp.path();
        let relative = Path::new(".worktrees").join("fd-fd-session-1024");
        let resolved =
            resolve_worktree(&root, &relative.to_string_lossy()).expect("relative worktree");
        assert_eq!(
            resolved,
            fs::canonicalize(tmp.dir.join(".worktrees").join("fd-fd-session-1024"))
                .expect("canonical relative worktree")
        );
        let absolute = tmp.dir.join("absolute").join("fd-fd-session-1024");
        let resolved =
            resolve_worktree(&root, &absolute.to_string_lossy()).expect("absolute worktree");
        assert_eq!(
            resolved,
            fs::canonicalize(&absolute).expect("canonical absolute worktree")
        );
    }

    #[test]
    fn resolve_session_worktree_uses_fd_session_id_leaf() {
        let tmp = TaskTmp::new();
        let resolved =
            resolve_session_worktree(&tmp.path(), "session-7").expect("session-owned worktree");
        assert_eq!(
            resolved,
            fs::canonicalize(tmp.dir.join(".worktrees").join("fd-session-7"))
                .expect("canonical session worktree")
        );
    }

    #[test]
    fn resolve_session_worktree_rejects_unsafe_session_ids() {
        let tmp = TaskTmp::new();
        for bad in ["", "..", "a/b", "a\\..\\b", "/abs", "C:\\outside", "."] {
            let error =
                resolve_session_worktree(&tmp.path(), bad).expect_err("unsafe session id rejected");
            assert!(
                error.to_string().contains("session_id"),
                "unexpected reason: {error}"
            );
        }
    }

    #[test]
    fn profile_skeleton_leaves_profile_id_unbound() {
        // Skeleton is only a pre-materialization placeholder; the durable
        // profile.json written by materialize uses fd_-prefixed keys.
        let profile = profile_skeleton("session-7", "dsh");
        assert_eq!(profile["session_id"], "session-7");
        assert_eq!(profile["agent_id"], "dsh");
        assert!(profile["profile_id"].is_null());
    }

    #[test]
    fn write_profile_skeleton_reports_filesystem_errors() {
        let tmp = TaskTmp::new();
        fs::write(tmp.dir.join(".foundry"), "not a directory").expect("block foundry directory");
        let dir_error =
            write_profile_skeleton(&tmp.dir, "session-7", "dsh", default_profile_serializer)
                .expect_err("foundry directory cannot be created");
        assert!(dir_error.to_string().contains("profile.json 目录创建失败"));

        let other = TaskTmp::new();
        let foundry = other.dir.join(".foundry");
        fs::create_dir_all(&foundry).expect("create foundry");
        fs::create_dir_all(foundry.join("profile.json")).expect("block profile file");
        let write_error =
            write_profile_skeleton(&other.dir, "session-7", "dsh", default_profile_serializer)
                .expect_err("profile file cannot be written");
        assert!(write_error
            .to_string()
            .contains("profile.json 骨架写入失败"));
    }

    #[test]
    fn profile_serialization_failure_is_readable() {
        let tmp = TaskTmp::new();
        let assign = request(&tmp.path(), "ignored-by-session-driven-node");
        let calls = Calls::default();
        let executor = FakeExecutor {
            calls: calls.clone(),
            ..FakeExecutor::new()
        };
        let mut runner = TaskRunner::new(executor)
            .with_profile_serializer(failing_serializer_error as Serializer);
        let mut sessions = SessionManager::new();
        let report = runner
            .run(&mut sessions, &assign, "node-1")
            .expect("failure report");
        assert_eq!(report.state, TaskState::Failed);
        assert!(report
            .reason
            .as_deref()
            .expect("reason")
            .contains("profile.json 序列化失败"));
        assert_eq!(calls.counts(), (0, 0, 0));
    }

    #[cfg(unix)]
    #[test]
    fn resolve_worktree_rejects_symlink_escape() {
        let tmp = TaskTmp::new();
        let root = tmp.path();
        let inside = tmp.dir.join("inside");
        let outside = tmp
            .dir
            .parent()
            .expect("temp root has a parent")
            .join(format!(
                "{}-symlink-outside",
                tmp.dir.file_name().unwrap_or_default().to_string_lossy()
            ));
        fs::create_dir_all(&inside).expect("create symlink source");
        fs::create_dir_all(&outside).expect("create symlink target");
        let link = tmp.dir.join("escape");
        std::os::unix::fs::symlink(&outside, &link).expect("create escape symlink");
        let error = resolve_worktree(&root, "escape").expect_err("symlink escape rejected");
        assert!(
            error.to_string().contains("越出绑定 cwd"),
            "unexpected reason: {error}"
        );
        fs::remove_dir_all(&outside).expect("remove symlink target");
    }

    #[test]
    fn resolve_worktree_creates_then_reuses_directory() {
        let tmp = TaskTmp::new();
        let root = tmp.path();
        let target = tmp.dir.join(".worktrees").join("reuse");
        let first = resolve_worktree(&root, &target.to_string_lossy()).expect("first resolve");
        assert!(first.is_dir());
        fs::write(first.join("keep.txt"), "kept").expect("write sentinel");
        let second = resolve_worktree(&root, &target.to_string_lossy()).expect("second resolve");
        assert_eq!(first, second);
        assert!(second.join("keep.txt").is_file());
        assert!(tmp.dir.join("keep-sentinel").metadata().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn resolve_worktree_accepts_absolute_child_through_symlinked_root() {
        let tmp = TaskTmp::new();
        let alias_name = format!(
            "{}-alias",
            tmp.dir.file_name().unwrap_or_default().to_string_lossy()
        );
        let alias = tmp
            .dir
            .parent()
            .expect("temp root has a parent")
            .join(alias_name);
        std::os::unix::fs::symlink(&tmp.dir, &alias).expect("create root alias symlink");
        let candidate = alias.join("via-alias");
        let resolved = resolve_worktree(&alias.to_string_lossy(), &candidate.to_string_lossy())
            .expect("absolute child through symlinked root");
        assert_eq!(
            resolved,
            fs::canonicalize(&candidate).expect("canonical absolute worktree")
        );
        fs::remove_file(&alias).expect("remove root alias symlink");
    }

    #[test]
    fn resolve_worktree_rejects_parent_and_windows_escapes() {
        let tmp = TaskTmp::new();
        let root = tmp.path();
        let outside_name = format!(
            "{}-outside",
            tmp.dir.file_name().unwrap_or_default().to_string_lossy()
        );
        let outside = tmp
            .dir
            .parent()
            .expect("temp root has a parent")
            .join(outside_name);
        fs::create_dir_all(&outside).expect("create outside");
        for bad in [
            "../outside",
            outside.to_string_lossy().as_ref(),
            "C:\\outside",
            "..\\escape",
        ] {
            let error = resolve_worktree(&root, bad).expect_err("path must be rejected");
            assert!(
                error.to_string().contains("拒绝执行")
                    || error.to_string().contains("越出绑定 cwd"),
                "unexpected reason: {error}"
            );
        }
        fs::remove_dir_all(&outside).expect("remove outside");
        let parent_error = resolve_worktree("../outside", "task").expect_err("cwd parent rejected");
        assert!(parent_error.to_string().contains("cwd 含 .."));
        let root_error = resolve_worktree(&root, ".").expect_err("cwd itself rejected");
        assert!(root_error.to_string().contains("不能等于绑定 cwd"));
    }

    #[test]
    fn successful_report_carries_text_summary_and_identity() {
        let tmp = TaskTmp::new();
        let assign = request(&tmp.path(), "ignored-by-session-driven-node");
        let expected_worktree = fs::canonicalize(&tmp.dir)
            .expect("canonical temp root")
            .join(".worktrees")
            .join("fd-fd-session-1024");
        let (report, calls) = run(FakeExecutor::new(), &assign);
        assert_eq!(report.execution_id, "exec-fd-session-1024");
        assert_eq!(report.task_id, "fd-session-1024");
        assert_eq!(report.node_id, "node-1");
        assert_eq!(report.state, TaskState::Review);
        assert_eq!(report.reason, None);
        assert!(report.finished_at.is_some());
        let json: serde_json::Value =
            serde_json::from_str(report.output_json.as_deref().unwrap_or(""))
                .expect("output_json is JSON");
        assert_eq!(json["text"], "agent output");
        assert_eq!(json["source"], "agent_message_chunk");
        assert_eq!(calls.counts(), (1, 1, 1));
        let (session_id, cwd, agent_bin) = calls.starts.borrow()[0].clone();
        assert_eq!(session_id, "fd-session-1024");
        assert_eq!(agent_bin, "dsh");
        assert_eq!(cwd, expected_worktree.to_string_lossy());
        let profile = calls.profiles.borrow()[0].clone();
        // By ACP start the skeleton has been replaced by the materialized
        // profile.json, whose keys carry the fd_ prefix.
        assert_eq!(profile["fd_session_id"], "fd-session-1024");
        assert_eq!(profile["fd_agent_id"], "dsh");
        assert_eq!(profile["fd_profile_id"], "");
        assert!(
            !expected_worktree.exists(),
            "worktree cleaned up after success"
        );
        let prompt = &calls.prompts.borrow()[0].1;
        assert!(prompt.contains("implement the feature"));
        assert!(prompt.contains("tests pass"));
        assert!(prompt.contains("需人工验收"));
    }

    #[test]
    fn duplicate_execution_id_replays_report_without_extra_agent_calls() {
        let tmp = TaskTmp::new();
        let assign = request(&tmp.path(), "ignored-by-session-driven-node");
        let calls = Calls::default();
        let executor = FakeExecutor {
            calls: calls.clone(),
            ..FakeExecutor::new()
        };
        let mut runner = TaskRunner::new(executor);
        let mut sessions = SessionManager::new();
        let first = runner
            .run(&mut sessions, &assign, "node-1")
            .expect("first report");
        assert_eq!(calls.counts(), (1, 1, 1));

        let second = runner
            .run(&mut sessions, &assign, "node-1")
            .expect("replayed report");
        assert_eq!(first, second);
        assert_eq!(calls.counts(), (1, 1, 1));

        // Control group: a fresh runner really executes the same assignment.
        let (_, control_calls) = run(FakeExecutor::new(), &assign);
        assert_eq!(control_calls.counts(), (1, 1, 1));
    }

    #[test]
    fn executor_failures_produce_readable_failed_reports() {
        let tmp = TaskTmp::new();
        let assign = request(&tmp.path(), "ignored-by-session-driven-node");
        let expected_worktree = fs::canonicalize(&tmp.dir)
            .expect("canonical temp root")
            .join(".worktrees")
            .join("fd-fd-session-1024");
        type FailureCase = (
            Option<&'static str>,
            Option<&'static str>,
            Option<&'static str>,
            Option<Serializer>,
            &'static str,
        );
        let cases: [FailureCase; 4] = [
            (
                Some("start boom"),
                None,
                None,
                None,
                "任务会话启动失败：start boom",
            ),
            (
                None,
                Some("prompt boom"),
                None,
                None,
                "任务会话提示失败：prompt boom",
            ),
            (
                None,
                None,
                Some("finish boom"),
                None,
                "任务会话关闭失败：finish boom",
            ),
            (
                None,
                None,
                None,
                Some(failing_serializer_error as Serializer),
                "任务产出摘要序列化失败",
            ),
        ];
        for (start_error, prompt_error, finish_error, serializer, expected) in cases {
            let executor = FakeExecutor {
                start_error: start_error.map(str::to_owned),
                prompt_error: prompt_error.map(str::to_owned),
                finish_error: finish_error.map(str::to_owned),
                ..FakeExecutor::new()
            };
            let mut runner = TaskRunner::new(executor);
            if let Some(serializer) = serializer {
                runner = runner.with_serializer(serializer);
            }
            let mut sessions = SessionManager::new();
            let report = runner
                .run(&mut sessions, &assign, "node-1")
                .expect("failure report");
            assert_eq!(report.state, TaskState::Failed);
            assert_eq!(report.output_json, None);
            let reason = report.reason.expect("readable reason");
            assert!(reason.contains(expected), "unexpected reason: {reason}");
            assert!(
                !expected_worktree.exists(),
                "worktree cleaned up after failure"
            );
        }
    }

    #[test]
    fn unsafe_session_id_fails_before_worktree_creation() {
        let tmp = TaskTmp::new();
        let mut assign = request(&tmp.path(), "ignored-by-session-driven-node");
        assign.task_id = "../escape".to_owned();
        let calls = Calls::default();
        let executor = FakeExecutor {
            calls: calls.clone(),
            ..FakeExecutor::new()
        };
        let mut runner = TaskRunner::new(executor);
        let mut sessions = SessionManager::new();
        let report = runner
            .run(&mut sessions, &assign, "node-1")
            .expect("failure report");
        assert_eq!(report.state, TaskState::Failed);
        assert!(report
            .reason
            .as_deref()
            .expect("reason")
            .contains("session_id"));
        assert_eq!(calls.counts(), (0, 0, 0));
        assert!(!tmp.dir.join(".worktrees").join("fd-..").exists());
    }

    #[test]
    fn cleanup_failure_after_success_is_reported() {
        let tmp = TaskTmp::new();
        let assign = request(&tmp.path(), "ignored-by-session-driven-node");
        let expected_worktree = fs::canonicalize(&tmp.dir)
            .expect("canonical temp root")
            .join(".worktrees")
            .join("fd-fd-session-1024");
        let executor = FakeExecutor {
            break_cleanup: true,
            ..FakeExecutor::new()
        };
        let (report, calls) = run(executor, &assign);
        assert_eq!(report.state, TaskState::Review);
        assert_eq!(report.reason, None);
        let json: serde_json::Value =
            serde_json::from_str(report.output_json.as_deref().unwrap_or(""))
                .expect("output_json is JSON");
        assert_eq!(json["text"], "agent output");
        assert!(json["fd_cleanup_warning"]
            .as_str()
            .unwrap_or_default()
            .contains("worktree 清理失败"));
        assert_eq!(calls.counts(), (1, 1, 1));
        assert!(expected_worktree.is_file());
    }

    #[test]
    fn cleanup_warning_survives_non_object_output_via_reason() {
        let tmp = TaskTmp::new();
        let assign = request(&tmp.path(), "ignored-by-session-driven-node");
        // `TaskRunner.serializer` is also used for the success summary, so
        // return valid JSON there and a non-object JSON array on the cleanup
        // re-serialization call (second invocation).
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        fn json_then_non_object(_: &serde_json::Value) -> Result<String, serde_json::Error> {
            if CALLS.fetch_add(1, Ordering::SeqCst) == 0 {
                Ok(r#"{"text":"agent output"}"#.to_owned())
            } else {
                Ok(r#"["not","an","object"]"#.to_owned())
            }
        }
        let executor = FakeExecutor {
            break_cleanup: true,
            ..FakeExecutor::new()
        };
        CALLS.store(0, Ordering::SeqCst);
        let mut runner = TaskRunner::new(executor).with_serializer(json_then_non_object);
        let mut sessions = SessionManager::new();
        let report = runner
            .run(&mut sessions, &assign, "node-1")
            .expect("task report");
        assert_eq!(report.state, TaskState::Review);
        let reason = report.reason.expect("reason carries cleanup warning");
        assert!(reason.contains("fd_cleanup_warning"));
        assert!(reason.contains("worktree 清理失败"));
        // The non-object payload from the second serializer call is
        // rejected: the original summary output stays intact and the
        // warning rides the reason instead.
        assert_eq!(
            report.output_json.as_deref(),
            Some(r#"{"text":"agent output"}"#)
        );
    }

    #[test]
    fn cleanup_warning_survives_valid_json_parse_failure_via_reason() {
        let tmp = TaskTmp::new();
        let assign = request(&tmp.path(), "ignored-by-session-driven-node");
        // A serializer that emits valid JSON on the summary call and invalid
        // text on the cleanup re-serialization call exercises the parse-error
        // branch without disturbing the success path.
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        fn json_then_invalid(_: &serde_json::Value) -> Result<String, serde_json::Error> {
            if CALLS.fetch_add(1, Ordering::SeqCst) == 0 {
                Ok(r#"{"text":"agent output"}"#.to_owned())
            } else {
                Ok("not json at all".to_owned())
            }
        }
        let executor = FakeExecutor {
            break_cleanup: true,
            ..FakeExecutor::new()
        };
        CALLS.store(0, Ordering::SeqCst);
        let mut runner = TaskRunner::new(executor).with_serializer(json_then_invalid);
        let mut sessions = SessionManager::new();
        let report = runner
            .run(&mut sessions, &assign, "node-1")
            .expect("task report");
        assert_eq!(report.state, TaskState::Review);
        let reason = report.reason.expect("reason carries cleanup warning");
        assert!(reason.contains("fd_cleanup_warning"));
        assert!(reason.contains("worktree 清理失败"));
    }

    #[test]
    fn cleanup_warning_survives_serializer_failure_via_reason() {
        let tmp = TaskTmp::new();
        let assign = request(&tmp.path(), "ignored-by-session-driven-node");
        // Valid summary JSON on the first call, hard failure on the second
        // (cleanup re-serialization) call.
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        fn json_then_fail(_: &serde_json::Value) -> Result<String, serde_json::Error> {
            if CALLS.fetch_add(1, Ordering::SeqCst) == 0 {
                Ok(r#"{"text":"agent output"}"#.to_owned())
            } else {
                Err(serde_json::from_str::<serde_json::Value>("{")
                    .expect_err("invalid JSON fixture"))
            }
        }
        let executor = FakeExecutor {
            break_cleanup: true,
            ..FakeExecutor::new()
        };
        CALLS.store(0, Ordering::SeqCst);
        let mut runner = TaskRunner::new(executor).with_serializer(json_then_fail);
        let mut sessions = SessionManager::new();
        let report = runner
            .run(&mut sessions, &assign, "node-1")
            .expect("task report");
        assert_eq!(report.state, TaskState::Review);
        let reason = report.reason.expect("reason carries cleanup warning");
        assert!(reason.contains("fd_cleanup_warning"));
        assert!(reason.contains("worktree 清理失败"));
        assert_eq!(
            report.output_json.as_deref(),
            Some(r#"{"text":"agent output"}"#)
        );
    }

    #[test]
    fn cleanup_failure_after_prompt_error_keeps_both_reasons() {
        let tmp = TaskTmp::new();
        let assign = request(&tmp.path(), "ignored-by-session-driven-node");
        let executor = FakeExecutor {
            prompt_error: Some("prompt boom".to_owned()),
            break_cleanup: true,
            ..FakeExecutor::new()
        };
        let (report, calls) = run(executor, &assign);
        let reason = report.reason.expect("reason");
        assert!(reason.contains("任务会话提示失败：prompt boom"));
        assert!(reason.contains("worktree 清理失败"));
        assert_eq!(calls.counts(), (1, 1, 1));
    }

    #[test]
    fn identity_mismatch_produces_failed_report_without_agent_calls() {
        let tmp = TaskTmp::new();
        let assign = request(&tmp.path(), "ignored-by-session-driven-node");
        let calls = Calls::default();
        let executor = FakeExecutor {
            calls: calls.clone(),
            ..FakeExecutor::new()
        };
        let mut runner = TaskRunner::new(executor);
        let mut sessions = SessionManager::new();
        let report = runner
            .run(&mut sessions, &assign, "node-2")
            .expect("failure report");
        assert_eq!(report.state, TaskState::Failed);
        assert_eq!(report.node_id, "node-2");
        assert!(report
            .reason
            .as_deref()
            .expect("reason")
            .contains("node_id 与本机身份不一致"));
        assert_eq!(calls.counts(), (0, 0, 0));
    }

    #[test]
    fn prompt_failure_closes_session_and_keeps_close_error_readable() {
        let tmp = TaskTmp::new();
        let assign = request(&tmp.path(), "ignored-by-session-driven-node");
        let calls = Calls::default();
        let executor = FakeExecutor {
            calls: calls.clone(),
            prompt_error: Some("prompt boom".to_owned()),
            finish_error: Some("close boom".to_owned()),
            ..FakeExecutor::new()
        };
        let mut runner = TaskRunner::new(executor);
        let mut sessions = SessionManager::new();
        let report = runner
            .run(&mut sessions, &assign, "node-1")
            .expect("failure report");
        let reason = report.reason.expect("reason");
        assert!(reason.contains("prompt boom"));
        assert!(reason.contains("close boom"));
        assert_eq!(calls.counts(), (1, 1, 1));
    }

    #[test]
    fn failure_report_replaces_empty_reason() {
        let tmp = TaskTmp::new();
        let assign = request(&tmp.path(), "ignored-by-session-driven-node");
        let report = failure_report(&assign, "node-1", "   ").expect("failure report");
        assert_eq!(report.state, TaskState::Failed);
        assert!(report
            .reason
            .as_deref()
            .expect("reason")
            .contains("未提供原因"));
    }

    #[test]
    fn agent_text_from_payload_accepts_both_shapes_and_ignores_noise() {
        let flat = r#"{"sessionUpdate":"agent_message_chunk","text":"flat"}"#;
        let nested =
            r#"{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"nested"}}"#;
        assert_eq!(agent_text_from_payload(flat).as_deref(), Some("flat"));
        assert_eq!(agent_text_from_payload(nested).as_deref(), Some("nested"));
        assert_eq!(agent_text_from_payload("not-json"), None);
        assert_eq!(
            agent_text_from_payload(r#"{"sessionUpdate":"user_message_chunk","text":"x"}"#),
            None
        );
        assert_eq!(agent_text_from_payload(r#"{"sessionUpdate":42}"#), None);
        assert_eq!(
            agent_text_from_payload(r#"{"sessionUpdate":"agent_message_chunk"}"#),
            None
        );
        assert_eq!(
            agent_text_from_payload(
                r#"{"sessionUpdate":"agent_message_chunk","content":{"type":"text"}}"#
            ),
            None
        );
    }

    #[test]
    fn composed_prompt_omits_absent_metadata() {
        let mut assign = request("cwd", "worktree");
        assign.done_when_criteria = None;
        assign.done_when_description = String::new();
        assign.needs_human_acceptance = false;
        assert_eq!(composed_prompt(&assign, None), "implement the feature");
    }

    #[test]
    fn default_serializer_supports_readable_json() {
        let value = serde_json::json!({"text": "ok"});
        let json = default_output_serializer(&value).expect("serialize");
        assert_eq!(json, r#"{"text":"ok"}"#);
    }

    #[test]
    fn with_serializer_injects_failing_serializer() {
        let tmp = TaskTmp::new();
        let assign = request(&tmp.path(), "ignored-by-session-driven-node");
        let mut runner =
            TaskRunner::new(FakeExecutor::new()).with_serializer(failing_serializer_error);
        let mut sessions = SessionManager::new();
        let report = runner
            .run(&mut sessions, &assign, "node-1")
            .expect("failure report");
        assert_eq!(report.state, TaskState::Failed);
    }

    #[test]
    fn collect_agent_text_ignores_non_text_and_unparsable_events() {
        let mut sessions = SessionManager::new();
        sessions.push_raw_event("task-event", "tool_call", r#"{"tool":"read"}"#);
        sessions.push_raw_event("task-event", "text", "not json");
        sessions.push_raw_event(
            "task-event",
            "text",
            r#"{"sessionUpdate":"user_message_chunk","text":"ignored"}"#,
        );
        sessions.push_raw_event(
            "task-event",
            "text",
            r#"{"sessionUpdate":"agent_message_chunk","text":"kept"}"#,
        );
        let text = collect_agent_text(&mut sessions, "task-event");
        assert_eq!(text, "kept");
    }

    #[cfg(unix)]
    #[test]
    fn session_executor_runs_real_session_manager_end_to_end() {
        let tmp = TaskTmp::new();
        let agent_bin = make_task_agent(&tmp);
        let mut executor = SessionTaskExecutor;
        let mut sessions = SessionManager::new();
        let session_id = "task-production";
        executor
            .start(&mut sessions, session_id, &tmp.path(), &agent_bin)
            .expect("production start");
        let output = executor
            .prompt(&mut sessions, session_id, "do production work")
            .expect("production prompt");
        assert_eq!(output, "production executor output");
        executor
            .prompt(&mut sessions, "other-session", "unrelated work")
            .expect_err("unknown session stays outside production path");
        executor
            .finish(&mut sessions, session_id)
            .expect("production finish");
        assert!(sessions.is_empty());
    }

    #[test]
    fn session_executor_wraps_session_manager_errors() {
        let tmp = TaskTmp::new();
        let mut executor = SessionTaskExecutor;
        let mut sessions = SessionManager::new();
        let start_error = executor
            .start(
                &mut sessions,
                "missing-bin",
                &tmp.path(),
                "fdnode-missing-agent",
            )
            .expect_err("spawn failure");
        assert!(start_error.to_string().contains("任务会话启动失败"));
        let prompt_error = executor
            .prompt(&mut sessions, "unknown-session", "do work")
            .expect_err("unknown session");
        assert!(prompt_error.to_string().contains("任务会话提示失败"));
        let finish_error = executor
            .finish(&mut sessions, "unknown-session")
            .expect_err("unknown session");
        assert!(finish_error.to_string().contains("任务会话关闭失败"));
    }

    #[test]
    fn into_completed_hands_reports_back() {
        let tmp = TaskTmp::new();
        let assign = request(&tmp.path(), "ignored-by-session-driven-node");
        let mut runner = TaskRunner::new(FakeExecutor::new());
        let mut sessions = SessionManager::new();
        runner
            .run(&mut sessions, &assign, "node-1")
            .expect("task report");
        let completed = runner.into_completed();
        assert_eq!(completed.len(), 1);
        assert!(completed.contains_key("exec-fd-session-1024"));
    }
}
