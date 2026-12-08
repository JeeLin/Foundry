# Stage 1 protocol: task dispatch, state projection, and heartbeat load

This document is the wire contract for the v0.10.0 subtask 2 additions. It
covers the `Command` variants used for task dispatch, the shared task-state
vocabulary from `crates/protocol/src/vocabulary.rs`, the boolean `has_code`
project flag, and the optional load signals inside a heartbeat. The single
source of truth for Rust types and constants is `crates/protocol/src/lib.rs`
and `crates/protocol/src/vocabulary.rs`; this page exists so other crates and
reviewers can check field names, wire spellings, and missing-value semantics
without re-deriving them.

## Command variants

All commands are encoded with `serde` as a JSON object with the discriminator
key `command`, using `snake_case` for the tag and for every field name. The
three new variants are Hub → node only; a node sending one to the Hub is
ignored by `decide_command` (`crates/hub/src/ingress.rs`).

### `task_assign`

Hub → node. Dispatches one execution to a specific node and agent. The node
must use these values verbatim: it does not look up the task, project, or
execution again. `node_id` is the Hub's routing decision, not an identity
claim made by the node.

| Field                    | Wire type         | Meaning                                                                 |
| ------------------------ | ----------------- | ----------------------------------------------------------------------- |
| `execution_id`           | string            | Execution row id; unique per dispatch.                                  |
| `task_id`                | string            | Parent task id.                                                         |
| `project_id`             | string            | Project the task belongs to.                                            |
| `node_id`                | string            | Target node id selected by the Hub.                                     |
| `agent_id`               | string            | Agent id the node should run the prompt on.                             |
| `cwd`                    | string            | Working directory for the agent.                                        |
| `worktree_path`          | string            | Isolated git worktree for this execution.                               |
| `prompt`                 | string            | Literal prompt text sent to the agent.                                  |
| `done_when_criteria`     | string or `null`  | Optional machine-checkable completion criteria.                         |
| `done_when_description`  | string            | Human-readable description of the completion condition.                 |
| `needs_human_acceptance` | boolean           | Whether a human must accept the result before the execution is `done`.  |

Wire shape (all fields always present, `done_when_criteria` may be `null`):

```json
{
  "command": "task_assign",
  "execution_id": "exec-1",
  "task_id": "task-1",
  "project_id": "proj-1",
  "node_id": "node-a",
  "agent_id": "dsh",
  "cwd": "/work/proj",
  "worktree_path": "/work/proj/.worktrees/task-1",
  "prompt": "implement feature",
  "done_when_criteria": "tests pass",
  "done_when_description": "all checks green",
  "needs_human_acceptance": true
}
```

### `task_state_report`

node → Hub. Reports the state and optional output of a dispatched execution.

| Field          | Wire type         | Meaning                                                                 |
| -------------- | ----------------- | ----------------------------------------------------------------------- |
| `execution_id` | string            | Execution id from the matching `task_assign`.                           |
| `task_id`      | string            | Parent task id from the matching `task_assign`.                         |
| `node_id`      | string            | **Unverified identity claim.** The Hub compares it with the node id     |
|                |                   | established by the signed hello and rejects a mismatch; this frame      |
|                |                   | never establishes identity on its own.                                  |
| `state`        | string            | One of the six `TaskState` wire values below; unknown values are a      |
|                |                   | decode error, never a panic.                                            |
| `reason`       | string or `null`  | Failure/state-change reason; absent until the node has one.             |
| `output_json`  | string or `null`  | Serialized JSON output payload; absent until the node has one.          |
| `finished_at`  | integer or `null` | Unix timestamp in seconds; absent until the execution reaches a         |
|                |                   | terminal state.                                                         |

The `reason`, `output_json`, and `finished_at` keys are always emitted; their
value is `null` when the node has nothing to report. The `state` key is
typed as `vocabulary::TaskState`; serde delegates to `TaskState::from_wire`, so a
`"state": "cancelled"` (or a non-string state) fails decoding as a
`ProtocolError::Decode` with the rejected value in the message.

```json
{
  "command": "task_state_report",
  "execution_id": "exec-1",
  "task_id": "task-1",
  "node_id": "node-a",
  "state": "running",
  "reason": null,
  "output_json": null,
  "finished_at": null
}
```

### `project_archive_ack`

Hub → node. Acknowledges an archive request; a node sending it to the Hub is
ignored. Fields: `project_id` (string), `ok` (boolean), `error`
(string or `null`). Wire tag: `project_archive_ack`.

```json
{
  "command": "project_archive_ack",
  "project_id": "proj-1",
  "ok": true,
  "error": null
}
```

## Shared state wire values

`TaskState` is defined once in `crates/protocol/src/vocabulary.rs`; the execution
state constants mirror the same strings. `TaskStateReportPacket.state`
serializes through `TaskState::as_str` and deserializes through
`TaskState::from_wire` — there is no second hardcoded mapping in the wire
layer.

| `TaskState` variant | Wire value | `TASK_STATE_*` constant  | `EXECUTION_STATE_*` constant  |
| ------------------- | ---------- | ------------------------ | ----------------------------- |
| `Pending`           | `pending`  | `TASK_STATE_PENDING`     | `EXECUTION_STATE_PENDING`     |
| `Queued`            | `queued`   | `TASK_STATE_QUEUED`      | `EXECUTION_STATE_QUEUED`      |
| `Running`           | `running`  | `TASK_STATE_RUNNING`     | `EXECUTION_STATE_RUNNING`     |
| `Review`            | `review`   | `TASK_STATE_REVIEW`      | `EXECUTION_STATE_REVIEW`      |
| `Done`              | `done`     | `TASK_STATE_DONE`        | `EXECUTION_STATE_DONE`        |
| `Failed`            | `failed`   | `TASK_STATE_FAILED`      | `EXECUTION_STATE_FAILED`      |

Any other string is invalid on the wire and must be rejected at decode time.
No state literals are written outside `crates/protocol/src/vocabulary.rs`; code
that needs a value uses a constant or a `TaskState` variant.

## Project code flag and removed shape wire values

Projects no longer have a `shape` field or a `ProjectShape` type. The only
project form signal is `has_code: boolean`, stored as a SQLite integer and
projected on the wire as a real JSON boolean. `ProjectRequest.has_code` is an
optional boolean on create; the stored payload and API responses always carry
`has_code`.

The legacy wire values `center`, `mirror`, and `isolated` are rejected with a
single-source message from `reject_legacy_project_shape` /
`reject_project_shape_field` in `crates/protocol/src/vocabulary.rs`; no legacy
value is mapped to `has_code`, and there is no shape migration endpoint. Any
request carrying a `shape` field is rejected with HTTP 400, including unknown
values. This is a deliberate product decision for the current development
stage: old content is not migrated, only refused.

## Heartbeat load signals

Load signals are **optional keys inside the existing `Heartbeat.load` JSON
object**, not fields of `Heartbeat` or `HeartbeatPacket`. This keeps every
pre-v0.10.0 frame and every existing `Heartbeat` struct literal valid: an
older node simply omits the keys.

| Field path                 | JSON type | Valid range | `None` means                    |
| -------------------------- | --------- | ----------- | ------------------------------- |
| `Heartbeat.load.load_avg`  | number    | `[0, 1]`    | Not reported, or invalid        |
| `Heartbeat.load.memory_free_ratio` | number | `[0, 1]` | Not reported, or invalid        |
| `Heartbeat.load.cpu_usage` | number    | `[0, 1]`    | Not reported, or invalid        |

`load_avg` is the load average normalized per core; `memory_free_ratio` is
free bytes divided by total bytes; `cpu_usage` is the fraction of CPU in use.
All three are comparable ratios in `[0, 1]` so a scheduler can rank nodes
without special-casing units.

Read them through `Heartbeat::load_metrics() -> LoadMetrics`. The helper reads
the three keys with stable constants `HEARTBEAT_LOAD_AVG`,
`HEARTBEAT_MEMORY_FREE_RATIO`, and `HEARTBEAT_CPU_USAGE`. Missing key, missing
`load` object, non-numeric value, negative value, value above `1.0`, and
non-finite values (`NaN`, `+/-inf`) all map to `None` for that signal. This
never panics on a malformed frame. Ranking treats `None` as the conservative
value — the Hub must not fabricate a number the node did not report.

```json
{
  "node_id": "node-a",
  "timestamp": 1700000000,
  "node_version": "0.10.0",
  "capabilities": ["acp"],
  "load": {
    "load_avg": 0.5,
    "memory_free_ratio": 0.75,
    "cpu_usage": 0.25
  },
  "sessions": []
}
```

`Heartbeat.load` remains a free-form `serde_json::Value`; other keys (for
example `cpu`) are ignored by `load_metrics` and keep working as before.

## Compatibility and validation

- Old frames without the load keys decode unchanged and yield
  `LoadMetrics::default()` (all three signals `None`).
- Old `Heartbeat` struct literals in Rust remain valid; no new required fields
  were added to the struct.
- Unknown command variants and unknown task states are decode errors, not
  panics.
- Tests in `crates/protocol/src/lib.rs` cover exact wire strings, round-trips,
  unknown-state rejection, all three load cases (missing/present/abnormal),
  and the vocabulary constant mapping.
- `crates/protocol/src/vocabulary.rs` tests cover all three legacy shape
  values, unknown shape rejection, and `has_code` boolean projection; Hub tests
  verify that the same rejections are surfaced on POST `/api/projects`.
