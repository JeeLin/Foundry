//! Node-side task execution in an isolated worktree directory.
//!
//! The Hub owns scheduling and supplies both the binding cwd and the worktree
//! path. The node resolves both, refuses any path outside the binding root,
//! opens one ACP session in the worktree, prompts it, and reports a compact
//! text result. Permission confirmation remains local to the node; no fs or
//! terminal host capability is handed to the agent.

use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

use protocol::vocabulary::TaskState;
use protocol::{now_millis, TaskAssignRequest, TaskStateReportPacket};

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
type OutputSerializer = fn(&serde_json::Value) -> Result<String, serde_json::Error>;

fn default_output_serializer(value: &serde_json::Value) -> Result<String, serde_json::Error> {
    serde_json::to_string(value)
}

/// Executes assigned tasks and remembers one report per execution id so a
/// redelivered Hub frame replays the original result instead of re-running the
/// agent.
pub struct TaskRunner<E> {
    executor: E,
    completed: HashMap<String, TaskStateReportPacket>,
    serializer: OutputSerializer,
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
            failure: None,
        }
    }

    /// Inject the output serializer. Intended for tests; report errors stay
    /// readable in production because the default serializer never changes.
    pub fn with_serializer(mut self, serializer: OutputSerializer) -> Self {
        self.serializer = serializer;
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
        let report = self.execute(sessions, request, trusted_node_id);
        self.completed
            .insert(request.execution_id.clone(), report.clone());
        Ok(report)
    }

    fn execute(
        &mut self,
        sessions: &mut SessionManager,
        request: &TaskAssignRequest,
        trusted_node_id: &str,
    ) -> TaskStateReportPacket {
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

        let worktree = match resolve_worktree(&request.cwd, &request.worktree_path) {
            Ok(path) => path,
            Err(error) => return failure_report(request, trusted_node_id, &error.to_string()),
        };
        let worktree_cwd = worktree.to_string_lossy().into_owned();
        let session_id = format!("task-{}", request.execution_id);
        if let Err(error) =
            self.executor
                .start(sessions, &session_id, &worktree_cwd, &request.agent_id)
        {
            return failure_report(request, trusted_node_id, &error.to_string());
        }

        let prompt = composed_prompt(request);
        let prompt_result = self.executor.prompt(sessions, &session_id, &prompt);
        let close_result = self.executor.finish(sessions, &session_id);
        let output = match prompt_result {
            Ok(output) => output,
            Err(error) => {
                let reason = match close_result {
                    Ok(()) => error.to_string(),
                    Err(close_error) => format!("{}；关闭任务会话失败：{close_error}", error),
                };
                return failure_report(request, trusted_node_id, &reason);
            }
        };
        if let Err(error) = close_result {
            return failure_report(request, trusted_node_id, &error.to_string());
        }

        let summary = serde_json::json!({
            "text": output,
            "source": "agent_message_chunk",
        });
        let output_json = match (self.serializer)(&summary) {
            Ok(json) => json,
            Err(error) => {
                return failure_report(
                    request,
                    trusted_node_id,
                    &format!("任务产出摘要序列化失败：{error}"),
                )
            }
        };
        let finished_at = now_millis().ok();
        TaskStateReportPacket {
            execution_id: request.execution_id.clone(),
            task_id: request.task_id.clone(),
            node_id: trusted_node_id.to_owned(),
            state: TaskState::Review,
            reason: None,
            output_json: Some(output_json),
            finished_at,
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
pub fn failure_report(
    request: &TaskAssignRequest,
    trusted_node_id: &str,
    reason: &str,
) -> TaskStateReportPacket {
    TaskStateReportPacket {
        execution_id: request.execution_id.clone(),
        task_id: request.task_id.clone(),
        node_id: trusted_node_id.to_owned(),
        state: TaskState::Failed,
        reason: Some(non_empty_reason(reason)),
        output_json: None,
        finished_at: now_millis().ok(),
    }
}

fn non_empty_reason(reason: &str) -> String {
    if reason.trim().is_empty() {
        "任务执行失败（未提供原因）".to_owned()
    } else {
        reason.to_owned()
    }
}

/// Completion criteria are descriptive prompt text only. The node never
/// claims to have machine-verified them.
fn composed_prompt(request: &TaskAssignRequest) -> String {
    let mut parts = vec![request.prompt.clone()];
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
    reject_outside(&root, &candidate, "worktree_path 越出绑定 cwd")?;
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
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TMP: AtomicU64 = AtomicU64::new(0);

    const TASK_AGENT_INIT_RESULT: &str = r#"{"protocolVersion":1,"agentCapabilities":{"loadSession":false,"promptCapabilities":{},"sessionCapabilities":{},"mcpCapabilities":{},"auth":{}},"authMethods":[],"agentInfo":null,"_meta":null}"#;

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
        output: String,
    }

    impl FakeExecutor {
        fn new() -> Self {
            Self {
                calls: Calls::default(),
                start_error: None,
                prompt_error: None,
                finish_error: None,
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
            execution_id: "exec-1".to_owned(),
            task_id: "task-1".to_owned(),
            project_id: "proj-1".to_owned(),
            node_id: "node-1".to_owned(),
            agent_id: "dsh".to_owned(),
            cwd: cwd.to_owned(),
            worktree_path: worktree_path.to_owned(),
            prompt: "implement the feature".to_owned(),
            done_when_criteria: Some("tests pass".to_owned()),
            done_when_description: "all checks green".to_owned(),
            needs_human_acceptance: true,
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
        let relative = Path::new(".worktrees").join("task-1");
        let resolved =
            resolve_worktree(&root, &relative.to_string_lossy()).expect("relative worktree");
        assert_eq!(
            resolved,
            fs::canonicalize(tmp.dir.join(".worktrees").join("task-1"))
                .expect("canonical relative worktree")
        );
        let absolute = tmp.dir.join("absolute").join("task-1");
        let resolved =
            resolve_worktree(&root, &absolute.to_string_lossy()).expect("absolute worktree");
        assert_eq!(
            resolved,
            fs::canonicalize(&absolute).expect("canonical absolute worktree")
        );
    }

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
            error.to_string().contains("解析后越出绑定 cwd"),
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
        let assign = request(&tmp.path(), ".worktrees/task-1");
        let (report, calls) = run(FakeExecutor::new(), &assign);
        assert_eq!(report.execution_id, "exec-1");
        assert_eq!(report.task_id, "task-1");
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
        assert_eq!(session_id, "task-exec-1");
        assert_eq!(agent_bin, "dsh");
        assert!(cwd.contains(".worktrees"));
        let prompt = &calls.prompts.borrow()[0].1;
        assert!(prompt.contains("implement the feature"));
        assert!(prompt.contains("tests pass"));
        assert!(prompt.contains("需人工验收"));
    }

    #[test]
    fn duplicate_execution_id_replays_report_without_extra_agent_calls() {
        let tmp = TaskTmp::new();
        let assign = request(&tmp.path(), ".worktrees/dup");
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
        let assign = request(&tmp.path(), ".worktrees/fail");
        type FailureCase = (
            Option<&'static str>,
            Option<&'static str>,
            Option<&'static str>,
            Option<OutputSerializer>,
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
                Some(failing_serializer_error as OutputSerializer),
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
        }
    }

    #[test]
    fn identity_mismatch_produces_failed_report_without_agent_calls() {
        let tmp = TaskTmp::new();
        let assign = request(&tmp.path(), ".worktrees/identity");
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
        let assign = request(&tmp.path(), ".worktrees/prompt-close");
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
        let assign = request(&tmp.path(), ".worktrees/empty-reason");
        let report = failure_report(&assign, "node-1", "   ");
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
        assert_eq!(composed_prompt(&assign), "implement the feature");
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
        let assign = request(&tmp.path(), ".worktrees/serialize");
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
        let assign = request(&tmp.path(), ".worktrees/completed");
        let mut runner = TaskRunner::new(FakeExecutor::new());
        let mut sessions = SessionManager::new();
        runner
            .run(&mut sessions, &assign, "node-1")
            .expect("task report");
        let completed = runner.into_completed();
        assert_eq!(completed.len(), 1);
        assert!(completed.contains_key("exec-1"));
    }
}
