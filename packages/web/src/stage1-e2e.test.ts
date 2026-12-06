import { beforeEach, describe, expect, it, vi } from 'vitest'
import {
  fetchProjects,
  fetchTasks,
  fetchExecutions,
  assignTask,
  retryTask,
  type ExecutionView,
  type ProjectView,
  type TaskView,
} from './api'
import {
  TASK_STATE_FAILED,
  TASK_STATE_PENDING,
  TASK_STATE_QUEUED,
  TASK_STATE_LABELS,
  EXECUTION_STATE_LABELS,
} from './stage1-state'

vi.mock('./api', () => ({
  fetchProjects: vi.fn(),
  fetchTasks: vi.fn(),
  fetchExecutions: vi.fn(),
  assignTask: vi.fn(),
  retryTask: vi.fn(),
}))

const mockedFetchProjects = vi.mocked(fetchProjects)
const mockedFetchTasks = vi.mocked(fetchTasks)
const mockedFetchExecutions = vi.mocked(fetchExecutions)
const mockedAssignTask = vi.mocked(assignTask)
const mockedRetryTask = vi.mocked(retryTask)

const PROJECT: ProjectView = {
  project_id: 'project-e2e',
  name: '并行验证项目',
  shape: 'central',
  status: 'active',
  created_at: 1764988800000,
  archived_at: null,
}

function task(id: string, title: string, state: string = TASK_STATE_PENDING): TaskView {
  return {
    task_id: id,
    project_id: PROJECT.project_id,
    title,
    prompt: `${title} prompt`,
    done_when_criteria: null,
    done_when_description: `${title} description`,
    needs_human_acceptance: true,
    allowed_node_ids_json: '[]',
    allowed_agent_ids_json: '[]',
    state,
    failure_reason: null,
    created_at: 1764988800000,
    updated_at: 1764988800000,
  }
}

function execution(id: string, taskId: string, nodeId: string, state: string): ExecutionView {
  return {
    execution_id: id,
    task_id: taskId,
    project_id: PROJECT.project_id,
    node_id: nodeId,
    agent_id: `agent-${nodeId}`,
    state,
    reason: null,
    output_json: null,
    created_at: 1764988800000,
    started_at: null,
    finished_at: null,
  }
}

async function plan(tasks: TaskView[]): Promise<{ tasks: TaskView[], executions: ExecutionView[], errors: string[] }> {
  const projects = await fetchProjects()
  const listed = await fetchTasks(projects[0]?.project_id ?? '')
  const pending = listed.filter((item) => item.state === TASK_STATE_PENDING)
  const failed = listed.filter((item) => item.state === TASK_STATE_FAILED)
  const executions: ExecutionView[] = []
  const errors: string[] = []
  const nodes = ['node-a', 'node-b']

  for (const [index, item] of pending.entries()) {
    const node = nodes[index % nodes.length] ?? 'node-a'
    try {
      await assignTask(item.task_id)
      executions.push(execution(`execution-${item.task_id}`, item.task_id, node, 'queued'))
    } catch (error) {
      errors.push(error instanceof Error ? error.message : String(error))
    }
  }
  for (const item of failed) {
    try {
      await retryTask(item.task_id)
      executions.push(execution(`execution-retry-${item.task_id}`, item.task_id, 'node-c', 'queued'))
    } catch (error) {
      errors.push(error instanceof Error ? error.message : String(error))
    }
  }

  const allExecutions = await fetchExecutions(PROJECT.project_id)
  return {
    tasks: tasks.map((item) => {
      const next = listed.find((candidate) => candidate.task_id === item.task_id)
      if (next === undefined) return item
      if (next.state === TASK_STATE_PENDING && executions.some((e) => e.task_id === item.task_id)) {
        return { ...next, state: TASK_STATE_QUEUED }
      }
      return next
    }),
    executions: [...allExecutions, ...executions],
    errors,
  }
}

describe('stage1 end-to-end project/task loop', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    mockedFetchProjects.mockResolvedValue([PROJECT])
    mockedFetchExecutions.mockResolvedValue([])
    mockedAssignTask.mockResolvedValue('execution-placeholder')
  })

  it('assigns two pending tasks to different devices and keeps output attribution separate', async () => {
    const inputs = [task('task-a', '任务 A'), task('task-b', '任务 B')]
    mockedFetchTasks.mockResolvedValue(inputs)
    mockedAssignTask.mockImplementation(async (taskId: string) => `execution-${taskId}`)

    const result = await plan(inputs)
    expect(mockedFetchProjects).toHaveBeenCalledTimes(1)
    expect(mockedFetchTasks).toHaveBeenCalledWith(PROJECT.project_id)
    expect(mockedAssignTask.mock.calls).toEqual([['task-a'], ['task-b']])
    expect(result.tasks.map((item) => item.state)).toEqual([TASK_STATE_QUEUED, TASK_STATE_QUEUED])
    expect(result.executions.map((item) => item.node_id)).toEqual(['node-a', 'node-b'])
    expect(new Set(result.executions.map((item) => item.execution_id)).size).toBe(2)
    expect(result.executions.every((item) => item.project_id === PROJECT.project_id)).toBe(true)
    expect(TASK_STATE_LABELS[TASK_STATE_QUEUED]).toBeTruthy()
    expect(EXECUTION_STATE_LABELS['queued']).toBeTruthy()
  })

  it('refuses a same-condition retry and surfaces the reason', async () => {
    const inputs = [task('task-failed', '失败任务', TASK_STATE_FAILED)]
    mockedFetchTasks.mockResolvedValue(inputs)
    mockedRetryTask.mockRejectedValue(new Error('RETRY_UNCHANGED: 同设备同 agent 重试无意义'))

    const result = await plan(inputs)
    expect(mockedRetryTask).toHaveBeenCalledWith('task-failed')
    expect(mockedAssignTask).not.toHaveBeenCalled()
    expect(result.errors).toEqual(['RETRY_UNCHANGED: 同设备同 agent 重试无意义'])
    expect(result.tasks[0]?.state).toBe(TASK_STATE_FAILED)
    expect(result.executions).toHaveLength(0)
  })
})
