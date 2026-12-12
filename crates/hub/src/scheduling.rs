//! Deterministic task-placement helpers for stage 1.
//!
//! The functions here are pure: callers supply a snapshot of devices, the
//! task's project bindings and the current Hub time. No storage, socket or
//! clock access happens inside this module, so every placement decision can be
//! replayed by a unit test.

use std::collections::HashSet;

use crate::ingress;
use protocol::{AgentState, CAPABILITY_ACP};
use storage::{AgentScan, Binding, Device, Session};

/// A device plus the agent scans reported by that device at scheduling time.
///
/// Keeping scans inside the `devices` argument preserves the four-parameter
/// filter contract while still making ACP readiness a hard filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceSnapshot {
    pub device: Device,
    pub agent_scans: Vec<AgentScan>,
}

/// One device/agent pair that passed every hard filter.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub node_id: String,
    pub agent_id: String,
    /// Fixed workspace root used as the retry comparison point. Per-execution
    /// worktrees are created below this root by the node.
    pub worktree_start: String,
    /// Normalised load average used as the only ranking key.
    pub load_avg: f64,
    pub binding: Binding,
}

/// Why a task could not be placed. Reasons are Chinese and safe to return to
/// the operator; they never include signatures or raw identity material.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScheduleError {
    NoCandidate { reasons: Vec<String> },
}

pub const NODE_ALLOWLIST_EMPTY: &str = "任务没有可执行的设备白名单";
pub const AGENT_ALLOWLIST_EMPTY: &str = "任务没有可执行的 agent 白名单";
pub const NODE_ALLOWLIST_INVALID: &str = "任务设备白名单格式错误";
pub const AGENT_ALLOWLIST_INVALID: &str = "任务 agent 白名单格式错误";
pub const NO_CANDIDATE: &str = "没有满足全部硬过滤条件的执行候选";
pub const PROJECT_MISSING: &str = "任务缺少所属项目";
pub const RETRY_UNCHANGED: &str = "重试必须更换设备、agent 或工作区根目录";
pub const RETRY_HISTORY_MISSING: &str = "找不到上次执行记录，不能判断重试条件";
pub const DEVICE_OFFLINE: &str = "设备不在线";
pub const DEVICE_LOAD_MISSING: &str = "设备未报告有效负载";
pub const AGENT_NOT_READY: &str = "agent 未就绪";
pub const AGENT_NO_ACP: &str = "agent 不支持 ACP";
pub const AGENT_NOT_FOUND: &str = "agent 不存在";

/// A device is online only when its stored status and a fresh, non-future
/// heartbeat agree. The window is three heartbeat intervals.
pub const DEVICE_ONLINE_THRESHOLD_MS: i64 = (protocol::HEARTBEAT_INTERVAL_SECS * 3 * 1000) as i64;

pub fn device_is_online(device: &Device, now: i64) -> bool {
    let recent = device
        .last_heartbeat
        .is_some_and(|heartbeat| heartbeat <= now && now - heartbeat < DEVICE_ONLINE_THRESHOLD_MS);
    device.status == storage::DEVICE_STATUS_ONLINE && recent
}

/// Read the three heartbeat load signals from device metadata without ever
/// inventing a number for a missing or malformed field.
pub(crate) fn load_metrics_from_meta(meta_json: &str) -> protocol::LoadMetrics {
    let meta = ingress::parse_meta_object(meta_json);
    let load = meta.get("load").cloned().unwrap_or(serde_json::Value::Null);
    protocol::Heartbeat {
        node_id: String::new(),
        timestamp: 0,
        node_version: String::new(),
        capabilities: Vec::new(),
        load,
        sessions: Vec::new(),
    }
    .load_metrics()
}

fn parse_allow_list(
    raw: &str,
    empty_reason: &'static str,
    invalid_reason: &'static str,
) -> Result<Vec<String>, ScheduleError> {
    // A missing column never reaches here (callers pass ""); blank text and an
    // empty array both mean "no whitelist configured". A single JSON object
    // is legacy dirty data: the old environment-profile marker
    // (`{"fd_profile_id":...}`) that create_session no longer writes (it
    // stores the dedicated profile_id column now; storage backfills the
    // legacy marker into that column on open). The object carries no
    // whitelist restriction, so it expands to the empty reason instead of a
    // misleading invalid — a defensive read, not a current write path.
    if raw.trim().is_empty() {
        return Err(ScheduleError::NoCandidate {
            reasons: vec![empty_reason.to_owned()],
        });
    }
    let values: Vec<String> = match serde_json::from_str(raw) {
        Ok(values) => values,
        Err(_) => {
            if serde_json::from_str::<serde_json::Value>(raw)
                .map(|v| v.is_object())
                .unwrap_or(false)
            {
                return Err(ScheduleError::NoCandidate {
                    reasons: vec![empty_reason.to_owned()],
                });
            }
            return Err(ScheduleError::NoCandidate {
                reasons: vec![invalid_reason.to_owned()],
            });
        }
    };
    if values.is_empty() {
        return Err(ScheduleError::NoCandidate {
            reasons: vec![empty_reason.to_owned()],
        });
    }
    Ok(values)
}

/// Apply the hard filters in a fixed order: task allow-lists, project binding
/// and isolation, then device capability/load. Never relax a filter to produce
/// a candidate; return every reason gathered at the first failing stage.
pub fn filter_candidates(
    task: &Session,
    devices: &[DeviceSnapshot],
    bindings: &[Binding],
    now: i64,
) -> Result<Vec<Candidate>, ScheduleError> {
    let project_id = task
        .project_id
        .as_deref()
        .ok_or_else(|| ScheduleError::NoCandidate {
            reasons: vec![PROJECT_MISSING.to_owned()],
        })?;
    let allowed_node_ids = task.allowed_node_ids_json.as_deref().unwrap_or("");
    let allowed_agent_ids = task.allowed_agent_ids_json.as_deref().unwrap_or("");
    let allowed_nodes = parse_allow_list(
        allowed_node_ids,
        NODE_ALLOWLIST_EMPTY,
        NODE_ALLOWLIST_INVALID,
    )?;
    let allowed_agents = parse_allow_list(
        allowed_agent_ids,
        AGENT_ALLOWLIST_EMPTY,
        AGENT_ALLOWLIST_INVALID,
    )?;

    let node_set: HashSet<&str> = allowed_nodes.iter().map(String::as_str).collect();
    let stage1: Vec<&DeviceSnapshot> = devices
        .iter()
        .filter(|snapshot| node_set.contains(snapshot.device.node_id.as_str()))
        .collect();
    if stage1.is_empty() {
        let reasons = if devices.is_empty() {
            vec!["没有可调度设备".to_owned()]
        } else {
            vec![format!(
                "任务设备白名单中的设备不存在：{}",
                allowed_nodes.join("、")
            )]
        };
        return Err(ScheduleError::NoCandidate { reasons });
    }

    let stage2: Vec<(&DeviceSnapshot, &Binding)> = stage1
        .iter()
        .filter_map(|snapshot| {
            bindings
                .iter()
                .find(|binding| {
                    binding.project_id == project_id && binding.node_id == snapshot.device.node_id
                })
                .map(|binding| (*snapshot, binding))
        })
        .collect();
    if stage2.is_empty() {
        let reasons = stage1
            .iter()
            .map(|snapshot| {
                format!(
                    "设备 {} 未绑定到项目 {}",
                    snapshot.device.node_id, project_id
                )
            })
            .collect();
        return Err(ScheduleError::NoCandidate { reasons });
    }

    let mut candidates = Vec::new();
    let mut reasons = Vec::new();
    for (snapshot, binding) in stage2 {
        if !device_is_online(&snapshot.device, now) {
            reasons.push(format!("设备 {} 不在线", snapshot.device.node_id));
            continue;
        }
        let Some(load_avg) = load_metrics_from_meta(&snapshot.device.meta_json).load_avg else {
            reasons.push(format!("设备 {} 未报告有效负载", snapshot.device.node_id));
            continue;
        };
        for agent_id in &allowed_agents {
            let Some(scan) = snapshot
                .agent_scans
                .iter()
                .find(|scan| scan.agent_id == *agent_id)
            else {
                reasons.push(format!(
                    "设备 {} 上的 agent {} 不存在",
                    snapshot.device.node_id, agent_id
                ));
                continue;
            };
            if scan.state != AgentState::Ready.as_str() {
                reasons.push(format!(
                    "设备 {} 上的 agent {} 未就绪",
                    snapshot.device.node_id, agent_id
                ));
                continue;
            }
            let capabilities: Vec<String> =
                serde_json::from_str(&scan.capabilities_json).unwrap_or_default();
            if !capabilities
                .iter()
                .any(|capability| capability == CAPABILITY_ACP)
            {
                reasons.push(format!(
                    "设备 {} 上的 agent {} 不支持 ACP",
                    snapshot.device.node_id, agent_id
                ));
                continue;
            }
            candidates.push(Candidate {
                node_id: snapshot.device.node_id.clone(),
                agent_id: agent_id.clone(),
                worktree_start: binding.cwd.clone(),
                load_avg,
                binding: binding.clone(),
            });
        }
    }
    if candidates.is_empty() {
        return Err(ScheduleError::NoCandidate { reasons });
    }
    rank_candidates(candidates)
}

/// Rank only by load average, ascending. Equal load is broken by `node_id`
/// lexicographic order; a stable sort keeps the original order when both the
/// load and the node id are equal. No weighted composite score is used.
pub fn rank_candidates(mut candidates: Vec<Candidate>) -> Result<Vec<Candidate>, ScheduleError> {
    if candidates.is_empty() {
        return Err(ScheduleError::NoCandidate {
            reasons: vec![NO_CANDIDATE.to_owned()],
        });
    }
    candidates.sort_by(|left, right| {
        left.load_avg
            .total_cmp(&right.load_avg)
            .then_with(|| left.node_id.cmp(&right.node_id))
    });
    Ok(candidates)
}

/// Take the best candidate produced by [`filter_candidates`]. The filter never
/// returns an empty successful vector, but the conversion is explicit so callers
/// do not need `unwrap`.
pub fn first_candidate(candidates: Vec<Candidate>) -> Result<Candidate, ScheduleError> {
    candidates
        .into_iter()
        .next()
        .ok_or_else(|| ScheduleError::NoCandidate {
            reasons: vec![NO_CANDIDATE.to_owned()],
        })
}

/// A retry is allowed only when the device, agent or workspace root changed.
pub fn retry_is_distinct(previous: (&str, &str, &str), next: (&str, &str, &str)) -> bool {
    previous != next
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::vocabulary::{TASK_STATE_FAILED, TASK_STATE_PENDING};

    fn task(node_allow: &str, agent_allow: &str) -> Session {
        Session {
            session_id: "task-1".to_owned(),
            node_id: "node-a".to_owned(),
            agent_id: "dsh".to_owned(),
            origin: "fd_created".to_owned(),
            title: Some("title".to_owned()),
            cwd: "/workspace".to_owned(),
            state: Some(TASK_STATE_FAILED.to_owned()),
            created_at: 1,
            last_seq: 0,
            project_id: Some("project-1".to_owned()),
            prompt: Some("prompt".to_owned()),
            done_when_criteria: None,
            done_when_description: Some("done".to_owned()),
            needs_human_acceptance: false,
            failure_reason: Some("boom".to_owned()),
            allowed_node_ids_json: Some(node_allow.to_owned()),
            allowed_agent_ids_json: Some(agent_allow.to_owned()),
            profile_id: None,
            current_execution_id: None,
            updated_at: Some(1),
        }
    }

    fn device(node_id: &str, status: &str, meta: serde_json::Value) -> DeviceSnapshot {
        DeviceSnapshot {
            device: Device {
                node_id: node_id.to_owned(),
                fingerprint: format!("fp-{node_id}"),
                display_name: node_id.to_owned(),
                status: status.to_owned(),
                last_heartbeat: Some(1000),
                meta_json: meta.to_string(),
                created_at: 1,
            },
            agent_scans: vec![AgentScan {
                scan_id: format!("scan-{node_id}"),
                node_id: node_id.to_owned(),
                agent_id: "dsh".to_owned(),
                state: AgentState::Ready.as_str().to_owned(),
                capabilities_json: serde_json::json!([CAPABILITY_ACP]).to_string(),
                note: None,
                detected_bin: None,
                is_custom: false,
                scanned_at: 1,
            }],
        }
    }

    fn binding(node_id: &str, project_id: &str, cwd: &str) -> Binding {
        Binding {
            binding_id: format!("binding-{project_id}-{node_id}"),
            project_id: project_id.to_owned(),
            node_id: node_id.to_owned(),
            cwd: cwd.to_owned(),
            created_at: 1,
        }
    }

    fn reasons(error: ScheduleError) -> Vec<String> {
        match error {
            ScheduleError::NoCandidate { reasons } => reasons,
        }
    }

    fn assert_contains(haystack: &[String], needle: &str) {
        assert!(
            haystack.iter().any(|reason| reason.contains(needle)),
            "expected a reason containing {needle:?}, got {haystack:?}"
        );
    }

    #[test]
    fn filter_rejects_each_hard_condition_and_controls_reach_a_candidate() {
        let now = 1000;
        let base_task = task(r#"["node-a"]"#, r#"["dsh"]"#);
        let meta = serde_json::json!({ "load": { "load_avg": 0.25 } });
        let good = device("node-a", storage::DEVICE_STATUS_ONLINE, meta.clone());
        let bound = binding("node-a", "project-1", "/workspace");

        let ok = filter_candidates(
            &base_task,
            std::slice::from_ref(&good),
            std::slice::from_ref(&bound),
            now,
        )
        .expect("control must reach a candidate");
        assert_eq!(ok.len(), 1);
        assert_eq!(ok[0].node_id, "node-a");
        assert_eq!(ok[0].worktree_start, "/workspace");

        let empty_node = task("[]", r#"["dsh"]"#);
        assert_contains(
            &reasons(
                filter_candidates(
                    &empty_node,
                    std::slice::from_ref(&good),
                    std::slice::from_ref(&bound),
                    now,
                )
                .expect_err("empty node allow-list must fail"),
            ),
            NODE_ALLOWLIST_EMPTY,
        );
        let empty_agent = task(r#"["node-a"]"#, "[]");
        assert_contains(
            &reasons(
                filter_candidates(
                    &empty_agent,
                    std::slice::from_ref(&good),
                    std::slice::from_ref(&bound),
                    now,
                )
                .expect_err("empty agent allow-list must fail"),
            ),
            AGENT_ALLOWLIST_EMPTY,
        );

        let mut offline = good.clone();
        offline.device.status = storage::DEVICE_STATUS_OFFLINE.to_owned();
        assert_contains(
            &reasons(
                filter_candidates(&base_task, &[offline], std::slice::from_ref(&bound), now)
                    .expect_err("offline device must fail"),
            ),
            "设备 node-a 不在线",
        );

        let mut no_acp = good.clone();
        no_acp.agent_scans[0].capabilities_json = serde_json::json!(["session/list"]).to_string();
        assert_contains(
            &reasons(
                filter_candidates(&base_task, &[no_acp], std::slice::from_ref(&bound), now)
                    .expect_err("agent without ACP must fail"),
            ),
            "不支持 ACP",
        );

        assert_contains(
            &reasons(
                filter_candidates(&base_task, std::slice::from_ref(&good), &[], now)
                    .expect_err("unbound device must fail"),
            ),
            "未绑定",
        );

        let no_load = device(
            "node-a",
            storage::DEVICE_STATUS_ONLINE,
            serde_json::json!({}),
        );
        assert_contains(
            &reasons(
                filter_candidates(&base_task, &[no_load], std::slice::from_ref(&bound), now)
                    .expect_err("missing load must fail"),
            ),
            "未报告有效负载",
        );
    }

    #[test]
    fn filter_enforces_project_isolation_and_validates_allow_lists() {
        let now = 1000;
        let base_task = task(r#"["node-a"]"#, r#"["dsh"]"#);
        let good = device(
            "node-a",
            storage::DEVICE_STATUS_ONLINE,
            serde_json::json!({ "load": { "load_avg": 0.25 } }),
        );
        let other_project = binding("node-a", "project-2", "/elsewhere");
        assert_contains(
            &reasons(
                filter_candidates(
                    &base_task,
                    std::slice::from_ref(&good),
                    &[other_project],
                    now,
                )
                .expect_err("cross-project binding must not be reused"),
            ),
            "未绑定到项目",
        );

        let no_device = device(
            "node-b",
            storage::DEVICE_STATUS_ONLINE,
            serde_json::json!({ "load": { "load_avg": 0.25 } }),
        );
        assert_contains(
            &reasons(
                filter_candidates(&base_task, &[no_device], &[], now)
                    .expect_err("unknown whitelist node must fail"),
            ),
            "不存在",
        );
        assert!(filter_candidates(&base_task, &[], &[], now).is_err());

        let bad_nodes = task("not-json", r#"["dsh"]"#);
        assert_contains(
            &reasons(
                filter_candidates(&bad_nodes, std::slice::from_ref(&good), &[], now)
                    .expect_err("bad node allow-list must fail"),
            ),
            NODE_ALLOWLIST_INVALID,
        );
        let bad_agents = task(r#"["node-a"]"#, "not-json");
        assert_contains(
            &reasons(
                filter_candidates(&bad_agents, std::slice::from_ref(&good), &[], now)
                    .expect_err("bad agent allow-list must fail"),
            ),
            AGENT_ALLOWLIST_INVALID,
        );
    }

    #[test]
    fn filter_rejects_unready_and_missing_agents() {
        let now = 1000;
        let base_task = task(r#"["node-a"]"#, r#"["dsh"]"#);
        let bound = binding("node-a", "project-1", "/workspace");
        let mut unready = device(
            "node-a",
            storage::DEVICE_STATUS_ONLINE,
            serde_json::json!({ "load": { "load_avg": 0.25 } }),
        );
        unready.agent_scans[0].state = AgentState::Unavailable.as_str().to_owned();
        assert_contains(
            &reasons(
                filter_candidates(&base_task, &[unready], std::slice::from_ref(&bound), now)
                    .expect_err("unready agent must fail"),
            ),
            "未就绪",
        );

        let mut missing = device(
            "node-a",
            storage::DEVICE_STATUS_ONLINE,
            serde_json::json!({ "load": { "load_avg": 0.25 } }),
        );
        missing.agent_scans.clear();
        assert_contains(
            &reasons(
                filter_candidates(&base_task, &[missing], &[bound], now)
                    .expect_err("missing agent must fail"),
            ),
            "不存在",
        );
    }

    #[test]
    fn rank_candidates_sorts_by_load_then_node_id_and_is_stable_on_full_ties() {
        let binding = binding("node-a", "project-1", "/workspace");
        let make = |node: &str, agent: &str, load: f64| Candidate {
            node_id: node.to_owned(),
            agent_id: agent.to_owned(),
            worktree_start: "/workspace".to_owned(),
            load_avg: load,
            binding: binding.clone(),
        };
        let input = vec![
            make("node-b", "dsh", 0.10),
            make("node-a", "dsh", 0.80),
            make("node-a", "codex", 0.10),
            make("node-a", "dsh", 0.10),
        ];
        let ranked = rank_candidates(input).expect("rank");
        let actual: Vec<(&str, &str)> = ranked
            .iter()
            .map(|candidate| (candidate.node_id.as_str(), candidate.agent_id.as_str()))
            .collect();
        assert_eq!(
            actual,
            vec![
                ("node-a", "codex"),
                ("node-a", "dsh"),
                ("node-b", "dsh"),
                ("node-a", "dsh"),
            ]
        );

        let errors = reasons(rank_candidates(Vec::new()).expect_err("empty ranking must fail"));
        assert_eq!(errors, vec![NO_CANDIDATE]);
    }

    #[test]
    fn device_helpers_reject_future_stale_and_missing_heartbeats() {
        let meta = serde_json::json!({
            "load": {
                "load_avg": 0.25,
                "memory_free_ratio": 0.5,
                "cpu_usage": 2.0,
            }
        });
        let metrics = load_metrics_from_meta(&meta.to_string());
        assert_eq!(metrics.load_avg, Some(0.25));
        assert_eq!(metrics.memory_free_ratio, Some(0.5));
        assert_eq!(metrics.cpu_usage, None);
        assert_eq!(load_metrics_from_meta("{}").load_avg, None);

        let mut snapshot = device(
            "node-a",
            storage::DEVICE_STATUS_ONLINE,
            serde_json::json!({}),
        );
        snapshot.device.last_heartbeat = None;
        assert!(!device_is_online(&snapshot.device, 1000));
        snapshot.device.last_heartbeat = None;
        assert!(!device_is_online(&snapshot.device, 1000));
        snapshot.device.last_heartbeat = Some(1001);
        assert!(!device_is_online(&snapshot.device, 1000));
        snapshot.device.last_heartbeat = Some(1000 - DEVICE_ONLINE_THRESHOLD_MS);
        assert!(!device_is_online(&snapshot.device, 1000));
        snapshot.device.last_heartbeat = Some(1000);
        assert!(device_is_online(&snapshot.device, 1000));
    }

    #[test]
    fn first_candidate_and_retry_key_are_explicit() {
        let binding = binding("node-a", "project-1", "/workspace");
        let candidate = Candidate {
            node_id: "node-a".to_owned(),
            agent_id: "dsh".to_owned(),
            worktree_start: "/workspace".to_owned(),
            load_avg: 0.25,
            binding: binding.clone(),
        };
        let selected = first_candidate(vec![candidate.clone()]).expect("candidate exists");
        assert_eq!(selected, candidate);
        assert_eq!(
            reasons(first_candidate(Vec::new()).expect_err("empty must fail")),
            vec![NO_CANDIDATE]
        );

        let previous = ("node-a", "dsh", "/workspace");
        assert!(!retry_is_distinct(
            previous,
            ("node-a", "dsh", "/workspace")
        ));
        assert!(retry_is_distinct(previous, ("node-b", "dsh", "/workspace")));
        assert!(retry_is_distinct(
            previous,
            ("node-a", "codex", "/workspace")
        ));
        assert!(retry_is_distinct(previous, ("node-a", "dsh", "/other")));
    }

    #[test]
    fn pending_task_fixture_is_constructible() {
        let mut pending = task(r#"["node-a"]"#, r#"["dsh"]"#);
        pending.state = Some(TASK_STATE_PENDING.to_owned());
        pending.failure_reason = None;
        assert_eq!(pending.state.as_deref(), Some(TASK_STATE_PENDING));
    }

    #[test]
    fn profile_marker_object_is_empty_allow_list_not_invalid() {
        // Legacy dirty data defence: a single JSON object in the agent
        // column is the old environment-profile marker (`{"fd_profile_id":...}`)
        // that create_session no longer writes (it stores the dedicated
        // profile_id column now; storage backfills the legacy marker into
        // that column on open). The object carries no whitelist restriction,
        // so scheduling must report the
        // *empty* allow-list reason — never the misleading invalid-format
        // reason — at both the parse helper and the filter entry point.
        let marker = r#"{"fd_profile_id":"env-1"}"#;
        let agent_errors = parse_allow_list(marker, AGENT_ALLOWLIST_EMPTY, AGENT_ALLOWLIST_INVALID)
            .expect_err("profile marker carries no agent whitelist");
        assert_eq!(reasons(agent_errors), vec![AGENT_ALLOWLIST_EMPTY]);
        let node_errors = parse_allow_list(marker, NODE_ALLOWLIST_EMPTY, NODE_ALLOWLIST_INVALID)
            .expect_err("profile marker carries no node whitelist");
        assert_eq!(reasons(node_errors), vec![NODE_ALLOWLIST_EMPTY]);

        let now = 1000;
        let bound = binding("node-a", "project-1", "/workspace");
        let good = device(
            "node-a",
            storage::DEVICE_STATUS_ONLINE,
            serde_json::json!({ "load": { "load_avg": 0.25 } }),
        );
        let marked = task(r#"["node-a"]"#, marker);
        let errors = reasons(
            filter_candidates(
                &marked,
                std::slice::from_ref(&good),
                std::slice::from_ref(&bound),
                now,
            )
            .expect_err("profile marker must not schedule"),
        );
        assert_eq!(errors, vec![AGENT_ALLOWLIST_EMPTY]);
        assert!(
            !errors.iter().any(|reason| reason.contains("格式错误")),
            "profile marker must not produce an invalid-format reason: {errors:?}"
        );

        let marked_nodes = task(marker, r#"["dsh"]"#);
        let errors = reasons(
            filter_candidates(&marked_nodes, &[good], &[bound], now)
                .expect_err("profile marker must not schedule"),
        );
        assert_eq!(errors, vec![NODE_ALLOWLIST_EMPTY]);
    }
}
