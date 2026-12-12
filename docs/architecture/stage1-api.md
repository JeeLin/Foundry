# Stage 1 Hub API

All endpoints require the Hub web session cookie. Unauthenticated requests return `401` with `{"error":"..."}`; storage/clock/lock failures return `500` with a generic subsystem message and never expose SQL text.

## Session state semantics

A Hub-owned session is the single store for both conversations and tasks. `Session.state` is `Option<String>`: SQL `NULL` is a plain conversation, while a task carries a lowercase `TaskState` wire value (`pending`, `queued`, `running`, `review`, `done`, `failed`). The one-time storage migration `migrate_session_state_nullable` rewrites the old runtime value `Idle` (case-insensitive) to `NULL`, so an idle conversation remains a conversation. ACP runtime states (`Idle`, `Running`, `Released`, `Failed`, sent by node `SessionState` events) are not task status: `task_assign` arguments and `task_state_report` carry `vocabulary::TaskState` values only, and scheduling reads protocol task states from `session` rows. The old `task` table does not participate in runtime state; no ACP runtime state is written into task status.

Shared task fields: `done_when_criteria` (machine-checkable track), `done_when_description` (human-readable completion description) and `needs_human_acceptance` are always present in task payloads. When no criteria are supplied the Hub sets `needs_human_acceptance=true`. `failure_reason` is always visible on task payloads and `reason` on execution payloads. Failed tasks are terminal here: the Hub never auto-returns them to `pending`.

| Method | Path | Request | Success | Errors |
| --- | --- | --- | --- | --- |
| GET | `/api/projects` | - | `200` `{"projects":[ProjectPayload]}`, each payload carries `has_code` | `401`, `500` |
| POST | `/api/projects` | `{"name","has_code"?}` | `201` `ProjectPayload` | `400` empty name, `401`, `500` |
| GET | `/api/projects/{project_id}/tasks` | - | `200` `{"tasks":[TaskPayload]}` | `401`, `404` unknown project, `500` |
| POST | `/api/projects/{project_id}/tasks` | `{"title","prompt","done_when_criteria"?,"done_when_description","allowed_node_ids"?,"allowed_agent_ids"?}` | `201` `TaskPayload` | `400` required fields, `401`, `404`, `409` archived/invalid project, `500` |
| POST | `/api/projects/{project_id}/archive` | - | `200` `ProjectPayload` | `401`, `404`, `409` already archived/invalid state, `500` |
| POST | `/api/projects/{project_id}/restore` | - | `200` `ProjectPayload` (`status` `active`, `archived_at` `null`) | `401`, `404`, `409` not archived (`项目未归档，不能还原`)/invalid state, `500` |
| POST | `/api/tasks/{task_id}/assign` | - | `200` `{"execution_id"}` | `401`, `404`, `409` illegal state/candidate/binding/offline node, `500` |
| POST | `/api/tasks/{task_id}/retry` | - | `200` `{"execution_id"}` (same success path and payload as `assign`) | `401`, `404`, `409` non-failed task, `409` changed-condition required, `500` |
| GET | `/api/tasks/{task_id}/executions` | - | `200` `{"executions":[ExecutionPayload]}` | `401`, `404`, `500` |
| POST | `/api/sessions` | `{"agent_id","project_id"?,"node_id"?,"cwd"?,"profile_id"?}` | `200` `{"session_id","accepted":true}` | `401`, `404` no matching agent scan / closed live socket, `500` |
| POST | `/api/sessions/{session_id}/promote` | `{"done_when_criteria"?:[string],"done_when_description":string,"needs_human_acceptance"?}` | `200` | `400` blank description, `401`, `404`, `409` no project, `500` |
| POST | `/api/sessions/{session_id}/demote` | - | `200` | `401`, `404`, `409` state not `pending`/`review`, `500` |
| GET | `/api/home` | - | `200` `HomePayload` | `401`, `500` |

`ProjectPayload`: `project_id`, `name`, `has_code`, `status`, `created_at`, `archived_at`.
`TaskPayload`: `task_id`, `project_id`, `title`, `prompt`, `done_when_criteria`, `done_when_description`, `allowed_node_ids_json`, `allowed_agent_ids_json`, `needs_human_acceptance`, `state`, `failure_reason`, `created_at`, `updated_at`.
`ExecutionPayload`: `execution_id`, `task_id`, `project_id`, `node_id`, `agent_id`, `state`, `reason`, `output_json`, `created_at`, `started_at`, `finished_at`.
`HomePayload`: `pending`, `running`, `review`, `recent`, each an array of `HomeTaskView` (`session_id`, `project_id`, `title`, `prompt`, `done_when_description`, `needs_human_acceptance`, `state`, `updated_at`). `pending` lists `pending` sessions, `running` lists `queued`/`running`, `review` lists `review`, and `recent` holds at most 20 sessions whose `state` is `NULL`; empty groups are `[]`.

`POST /api/sessions` selects an agent scan by `agent_id` (and optional `node_id`), falls back to the scan's `cwd` when the request `cwd` is absent or blank, stores the optional `project_id`, creates the session with `state = NULL`, and queues `SessionNew` to the selected node's live socket. If the frame cannot be queued the new row is deleted; a cleanup failure is reported as `500`, so a failed create never leaves an orphan session in the list.

`POST /api/sessions/{session_id}/promote` requires a non-blank `done_when_description` and a session already filed into a project (otherwise `409`). It writes `done_when_criteria` (JSON array text), `done_when_description`, `needs_human_acceptance` (requested value or `true` when no criteria are supplied) and `state = pending` in one storage statement.

`POST /api/sessions/{session_id}/demote` accepts only `pending` or `review` sessions. Under one storage lock it clears `done_when_criteria`, `done_when_description`, `failure_reason` and `current_execution_id`, sets `needs_human_acceptance = false` and `state = NULL`; any other state returns `409`.

`POST /api/projects` accepts only `name` and the boolean `has_code`; unknown fields are ignored by the normal deserializer. The one-time upgrade maps legacy `shape` values at migration time (`center → has_code = 1`, `mirror`/`isolated → has_code = 0`, unknown value rolls back) and then drops the column; no shape field exists in the HTTP API.

`GET /api/devices` additionally returns heartbeat load ratios `load_avg`, `memory_free_ratio`, `cpu_usage`. Missing, malformed or out-of-range values are `null`; the Hub never fabricates a load number.

Assign creates one queued execution and sends `Command::TaskAssign` to the selected node's live socket; the `session` row is moved to `queued` after the frame is accepted. The candidate selector is the shared scheduler described in [stage1-scheduling.md](stage1-scheduling.md). Retry compares `(node_id, agent_id, worktree_start)` from the previous execution and creates a new execution only when one differs; otherwise it returns `409`. A node's `TaskStateReport` updates the `execution` and `session` rows together; the old `task` table is not written at runtime. Failed tasks are terminal: `demote` accepts only `pending`/`review` and returns `409` for every other state including `failed`, so a failed task is retried (only when placement changed) or stays failed — it is never demoted.
