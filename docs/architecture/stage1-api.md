# Stage 1 Hub API

All endpoints require the Hub web session cookie. Unauthenticated requests return `401` with `{"error":"..."}`; storage/clock/lock failures return `500` with a generic subsystem message and never expose SQL text.

Shared task fields: `done_when_criteria` (machine-checkable track), `done_when_description` (human-readable completion description) and `needs_human_acceptance` are always present in task payloads. When no criteria are supplied the Hub sets `needs_human_acceptance=true`. `failure_reason` is always visible on task payloads and `reason` on execution payloads. Failed tasks are terminal here: the Hub never auto-returns them to `pending`.

| Method | Path | Request | Success | Errors |
| --- | --- | --- | --- | --- |
| GET | `/api/projects` | - | `200` `{"projects":[ProjectPayload]}` | `401`, `500` |
| POST | `/api/projects` | `{"name","has_code"?}` | `201` `ProjectPayload` | `400` empty name/removed `shape` field, `401`, `500` |
| GET | `/api/projects/{project_id}/tasks` | - | `200` `{"tasks":[TaskPayload]}` | `401`, `404` unknown project, `500` |
| POST | `/api/projects/{project_id}/tasks` | `{"title","prompt","done_when_criteria"?,"done_when_description","allowed_node_ids"?,"allowed_agent_ids"?}` | `201` `TaskPayload` | `400` required fields, `401`, `404`, `409` archived/invalid project, `500` |
| POST | `/api/projects/{project_id}/archive` | - | `200` `ProjectPayload` | `401`, `404`, `409` already archived/invalid state, `500` |
| POST | `/api/tasks/{task_id}/assign` | - | `200` `{"execution_id"}` | `401`, `404`, `409` illegal state/candidate/binding/offline node, `500` |
| POST | `/api/tasks/{task_id}/retry` | - | `409` readiness error | `401`, `404`, `409` non-failed task, `409` changed-condition required, `500` |
| GET | `/api/tasks/{task_id}/executions` | - | `200` `{"executions":[ExecutionPayload]}` | `401`, `404`, `500` |

`ProjectPayload`: `project_id`, `name`, `has_code`, `status`, `created_at`, `archived_at`.
`TaskPayload`: `task_id`, `project_id`, `title`, `prompt`, `done_when_criteria`, `done_when_description`, `allowed_node_ids_json`, `allowed_agent_ids_json`, `needs_human_acceptance`, `state`, `failure_reason`, `created_at`, `updated_at`.
`ExecutionPayload`: `execution_id`, `task_id`, `project_id`, `node_id`, `agent_id`, `state`, `reason`, `output_json`, `created_at`, `started_at`, `finished_at`.

`GET /api/devices` additionally returns heartbeat load ratios `load_avg`, `memory_free_ratio`, `cpu_usage`. Missing, malformed or out-of-range values are `null`; the Hub never fabricates a load number.

Assign creates one queued execution and sends `Command::TaskAssign` to the selected node's live socket. The initial candidate selector picks the first allowed node and agent; real scheduling and retry mutation arrive in subtask 5. Retry currently only validates that the task is failed and returns a readable readiness error; it deliberately changes no state.
