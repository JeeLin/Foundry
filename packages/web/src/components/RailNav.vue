<script setup lang="ts">
import { injectApp } from '../app-context'
import { computed, ref } from 'vue'
import type { Project, Resource } from '../api'

const {
  view,
  show,
  sessionDotClass,
  activeSession,
  openSession,
  inboxCount,
  environments,
  allResources,
  openResourceFromRail,
  projects,
  projectNameOf,
  openProject,
  openProjectForm,
  askArchiveProject,
  railSessionProjectFilter,
  railSessions,
  activeProjectId,
  archiveSessionAction,
} = injectApp()

const openMenu = ref('')
const openSessionMenu = ref('')

function toggleMenu(id: string): void {
  openMenu.value = openMenu.value === id ? '' : id
}

function toggleSessionMenu(id: string): void {
  openSessionMenu.value = openSessionMenu.value === id ? '' : id
}

function archiveSessionMenuAction(id: string): void {
  openSessionMenu.value = ''
  void archiveSessionAction(id)
}

function projectDot(project: Project): string {
  if (project.running_count) return 'dot-run'
  if (project.pending_count) return 'dot-warn'
  return 'dot-off'
}

function projectCount(project: Project): number {
  return project.running_count || project.pending_count || 0
}

function projectCountTitle(project: Project): string {
  return project.running_count ? '在跑' : '待处理'
}

function openProjectMenuAction(project: Project): void {
  openMenu.value = ''
  openProject(project.id)
}

function editProjectMenuAction(project: Project): void {
  openMenu.value = ''
  openProjectForm(project.id)
}

function archiveProjectMenuAction(project: Project): void {
  openMenu.value = ''
  askArchiveProject(project)
}

const unarchivedProjects = computed(() => projects.value.filter((project) => !project.archived))

const globalResources = computed<Resource[]>(() =>
  allResources.value
    .filter((resource) => resource.environment === '')
    .sort((left, right) => left.id - right.id),
)

function scopedResources(resources: Resource[], environment: string): Resource[] {
  return resources.filter((resource) => resource.environment === environment)
}
</script>

<template>
  <aside class="rail">
    <button type="button" class="brand" @click="show('chat')"><span class="mark">F</span>FOUNDRY</button>
    <nav aria-label="主导航" class="rail-nav">
      <button type="button" class="nav-item" :class="{ 'is-active': view === 'chat' }" data-scene="chat" data-test="rail-new-chat" @click="show('chat')"><span class="ico">＋</span><span class="t">新对话</span></button>
      <button type="button" class="nav-item" :class="{ 'is-active': view === 'inbox' }" data-scene="inbox" data-test="rail-inbox" @click="show('inbox')"><span class="ico">!</span><span class="t">收件箱</span><span v-if="inboxCount" id="inbox-count" class="badge" data-test="inbox-count">{{ inboxCount }}</span></button>

      <div class="nav-subtitle-row">
        <button type="button" class="nav-subtitle" data-test="rail-projects-title" @click="show('projects')">项目</button>
        <button type="button" class="subtitle-act" data-test="rail-project-new" title="新建项目" @click="openProjectForm()">＋</button>
      </div>
      <div class="rail-proj-list" data-test="rail-project-list">
        <div v-for="project in unarchivedProjects" :key="project.id" class="proj-item" :class="{ on: view === 'project' && activeProjectId === project.id, open: openMenu === project.id }" :data-test="`rail-project-${project.id}`" @click="openProject(project.id)">
          <span class="dot" :class="projectDot(project)"></span><span class="t">{{ project.name }}</span>
          <span v-if="projectCount(project)" class="badge" :title="projectCountTitle(project)">{{ projectCount(project) }}</span>
          <button type="button" class="more" :data-test="`rail-project-menu-${project.id}`" aria-label="项目操作" @click.stop="toggleMenu(project.id)">⋯</button>
          <div v-if="openMenu === project.id" class="inline-menu" :data-test="`rail-project-menu-panel-${project.id}`">
            <button type="button" :data-test="`rail-project-open-${project.id}`" @click.stop="openProjectMenuAction(project)">打开</button>
            <button type="button" :data-test="`rail-project-edit-${project.id}`" @click.stop="editProjectMenuAction(project)">编辑</button>
            <button type="button" :data-test="`rail-project-archive-${project.id}`" @click.stop="archiveProjectMenuAction(project)">归档</button>
          </div>
        </div>
        <p v-if="!unarchivedProjects.length" class="hint rail-empty">暂无项目</p>
      </div>

      <div class="nav-subtitle-row">
        <span class="nav-subtitle">会话</span>
        <select v-model="railSessionProjectFilter" class="subtitle-act" data-test="rail-session-project-filter" aria-label="按项目筛选会话">
          <option value="all">全部项目</option>
          <option value="none">无项目</option>
          <option v-for="project in unarchivedProjects" :key="project.id" :value="project.id">{{ project.name }}</option>
        </select>
      </div>
      <div class="sess-list" data-test="rail-session-list">
        <div v-for="session in railSessions" :key="session.id" class="sess-item rail-sess" :class="{ on: activeSession?.id === session.id && view === 'conversation', open: openSessionMenu === session.id }" :data-test="`rail-session-${session.id}`" @click="openSession(session)">
          <span class="dot" :class="sessionDotClass(session.status)"></span><span class="t">{{ session.title }}</span>
          <span v-if="session.project_id" class="rail-proj-name">{{ projectNameOf(session.project_id) }}</span>
          <button type="button" class="more" :data-test="`rail-session-menu-${session.id}`" aria-label="会话操作" @click.stop="toggleSessionMenu(session.id)">⋯</button>
          <div v-if="openSessionMenu === session.id" class="inline-menu" :data-test="`rail-session-menu-panel-${session.id}`">
            <button type="button" :data-test="`rail-session-archive-${session.id}`" @click.stop="archiveSessionMenuAction(session.id)">归档</button>
          </div>
        </div>
        <p v-if="!railSessions.length" class="hint rail-empty">暂无会话</p>
      </div>

      <details class="rail-details" data-test="rail-resources-details">
        <summary data-test="rail-resources-toggle" title="展开 / 收起资源">资源</summary>
        <div class="rail-res-list" data-test="rail-resources-list">
          <div class="rail-res-env" data-test="rail-resource-env-global">全局</div>
          <button v-for="res in globalResources" :key="`global-${res.id}`" type="button" class="sess-item rail-res-item" :data-test="`rail-resource-global-${res.id}`" @click="openResourceFromRail('', res)">
            <span class="ico-mini">{{ res.fd_kind === 'SSH' ? 'S' : res.mcp ? 'M' : 'R' }}</span><span class="t">{{ res.name }}</span><span class="badge">{{ res.fd_kind }}</span>
          </button>
          <p v-if="!globalResources.length" class="hint rail-empty" data-test="rail-resource-empty-global">暂无资源</p>
          <template v-for="env in environments" :key="env.name">
            <div class="rail-res-env" :data-test="`rail-resource-env-${env.name}`">{{ env.name }}</div>
            <button v-for="res in scopedResources(env.resources, env.name)" :key="`${env.name}-${res.id}`" type="button" class="sess-item rail-res-item" :data-test="`rail-resource-${res.id}`" @click="openResourceFromRail(env.name, res)">
              <span class="ico-mini">{{ res.fd_kind === 'SSH' ? 'S' : res.mcp ? 'M' : 'R' }}</span><span class="t">{{ res.name }}</span><span class="badge">{{ res.fd_kind }}</span>
            </button>
            <p v-if="!scopedResources(env.resources, env.name).length" class="hint rail-empty" :data-test="`rail-resource-empty-${env.name}`">暂无资源</p>
          </template>
          <p v-if="!environments.length" class="hint rail-empty">暂无资源</p>
        </div>
      </details>
    </nav>
  </aside>
</template>
