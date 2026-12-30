<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { injectApp } from '../app-context'
import { SESSION_DONE, SESSION_FAILED, SESSION_PENDING_DECISION, SESSION_REVIEW, SESSION_RUNNING } from '../model'
import type { ChatSession } from '../api'

const {
  projects,
  activeProjectId,
  sessions,
  projectIssues,
  projectIssuesLoading,
  projectIssuesError,
  loadProjectIssues,
  startIssueAction,
  show,
  openSession,
  askArchiveProject,
  openProjectForm,
  sel,
} = injectApp()

const columns = [
  { key: 'running', label: '在跑', status: SESSION_RUNNING, dot: 'dot-run' },
  { key: 'pending', label: '等你决定', status: SESSION_PENDING_DECISION, dot: 'dot-warn' },
  { key: 'review', label: '待验收', status: SESSION_REVIEW, dot: 'dot-warn' },
  { key: 'done', label: '已完成', status: SESSION_DONE, dot: 'dot-on' },
  { key: 'failed', label: '失败', status: SESSION_FAILED, dot: 'dot-err' },
]
const boardFilter = ref('')

const project = computed(() => projects.value.find((item) => item.id === activeProjectId.value) ?? null)

watch(project, (next) => {
  projectIssues.value = []
  projectIssuesError.value = ''
  projectIssuesLoading.value = false
  if (next?.git_repo) void loadProjectIssues(next.id)
}, { immediate: true })
const projectSessions = computed(() => (project.value ? sessions.value.filter((session) => !session.archived && session.project_id === project.value?.id) : []))
const countFor = (status: string): number => projectSessions.value.filter((session) => session.status === status).length
const sessionsFor = (status: string): ChatSession[] => projectSessions.value.filter((session) => session.status === status)
const visibleColumns = computed(() => columns.filter((column) => !boardFilter.value || column.status === boardFilter.value))

function toggleFilter(status: string): void {
  boardFilter.value = boardFilter.value === status ? '' : status
}

function sessionSteps(session: ChatSession): string {
  return session.fd_step_total > 0 ? `${session.fd_step_done} / ${session.fd_step_total} 步` : ''
}

function sessionSummary(session: ChatSession): string {
  if (session.fd_pr_url) return session.fd_pr_url
  const text = session.message || ''
  if (text.length > 40) return `${text.slice(0, 40)}…`
  return text || (session.status === SESSION_FAILED ? '执行失败' : '')
}

function startChat(): void {
  if (!project.value) return
  sel.project = project.value.id
  show('chat')
}

function editProject(): void {
  if (project.value) openProjectForm(project.value.id)
}
</script>

<template>
  <div class="view-inner" data-test="view-project">
    <div v-if="!project" class="pad" data-test="project-empty">
      <p class="hint">没有选中项目。</p>
      <button type="button" class="btn btn-sm" data-test="project-empty-back" @click="show('projects')">← 全部项目</button>
    </div>
    <template v-else>
      <div class="page-head">
        <button type="button" class="btn btn-ghost btn-sm" data-test="project-back" @click="show('projects')">← 全部项目</button>
        <h1>{{ project.name }}</h1>
        <span v-if="project.archived" class="chip" data-test="project-board-archived">已归档</span>
        <span v-for="env in project.environments" :key="env" class="chip accent">{{ env }}</span>
        <span v-if="project.git_repo" class="chip mono">{{ project.git_repo }} · {{ project.base_branch }}</span>
        <span class="chip">合入 {{ project.merge_strategy || 'pr_manual' }}</span>
        <span class="sp"></span>
        <button type="button" class="btn btn-sm" data-test="project-new-chat" @click="startChat">＋ 在此项目新对话</button>
        <button type="button" class="btn btn-sm" data-test="project-board-edit" @click="editProject">编辑</button>
        <button type="button" class="btn btn-sm" data-test="project-board-archive" @click="askArchiveProject(project)">归档</button>
      </div>
      <div class="pad">
        <section v-if="project.git_repo" class="issue-panel" data-test="project-issues">
          <div class="issue-head">
            <h3>Issues</h3>
            <span class="hint mono">{{ project.git_repo }}</span>
            <span class="sp"></span>
            <button type="button" class="btn btn-sm" data-test="project-issues-refresh" :disabled="projectIssuesLoading" @click="loadProjectIssues(project.id)">{{ projectIssuesLoading ? '拉取中…' : '刷新' }}</button>
          </div>
          <p v-if="projectIssuesError" class="hint issue-error" data-test="project-issues-error">{{ projectIssuesError }}</p>
          <p v-else-if="!projectIssuesLoading && !projectIssues.length" class="hint" data-test="project-issues-empty">暂无 open issue</p>
          <div v-else class="issue-list">
            <div v-for="issue in projectIssues" :key="issue.number" class="issue-card" data-test="project-issue-card">
              <div class="t"><span class="mono">#{{ issue.number }}</span> {{ issue.title }}</div>
              <div class="m">
                <span v-for="label in issue.labels" :key="label" class="chip">{{ label }}</span>
                <a v-if="issue.url" :href="issue.url" target="_blank" rel="noreferrer" class="chip mono" data-test="project-issue-link">查看 issue</a>
              </div>
              <button type="button" class="btn btn-primary btn-sm" data-test="project-issue-start" @click="startIssueAction(issue)">开始处理</button>
            </div>
          </div>
        </section>
        <div class="stat-cards">
          <button v-for="column in columns" :key="column.key" type="button" class="stat-card" :class="{ on: boardFilter === column.status }" :data-test="`proj-stat-${column.key}`" @click="toggleFilter(column.status)">
            <div class="n">{{ countFor(column.status) }}</div><div class="l">{{ column.label }}</div>
          </button>
        </div>
        <select v-model="boardFilter" class="field proj-status-filter" data-test="project-board-status-select" aria-label="按状态筛选">
          <option value="">全部状态</option>
          <option v-for="column in columns" :key="column.key" :value="column.status">{{ column.label }}</option>
        </select>
        <div class="proj-board">
          <div v-for="column in visibleColumns" :key="column.key" class="proj-col" :data-test="`proj-col-${column.key}`">
            <h3><span class="dot" :class="column.dot"></span>{{ column.label }}<span class="cnt">{{ countFor(column.status) }}</span></h3>
            <div v-for="session in sessionsFor(column.status)" :key="session.id" class="proj-card" :data-test="`project-card-${session.id}`" @click="openSession(session)">
              <div class="t">{{ session.title }}</div>
              <div class="m">
                <span v-if="session.node">{{ session.node }}</span>
                <span v-if="session.fd_work_branch"> · {{ session.fd_work_branch }}</span>
                <span v-if="session.fd_issue_number" data-test="project-card-issue"> · #{{ session.fd_issue_number }}</span>
                <span v-if="sessionSteps(session)"> · {{ sessionSteps(session) }}</span>
                <div v-if="sessionSummary(session)">{{ sessionSummary(session) }}</div>
              </div>
            </div>
            <p v-if="!sessionsFor(column.status).length" class="hint">暂无会话</p>
          </div>
        </div>
      </div>
    </template>
  </div>
</template>
