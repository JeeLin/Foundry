<script setup lang="ts">
import { computed } from 'vue'
import { injectApp } from '../app-context'

const { runtimeProjectStats, environments, projects, tasks, selectedProjectName, selectedEnvironmentName, openProjects, show, openForm, openTask, currentEnvironment, selectEnvironment, openArchive, openDelete } = injectApp()

const project = computed(() => projects.value.find((item) => item.name === selectedProjectName.value) ?? null)
const visibleTasks = computed(() => (project.value ? tasks.value.filter((task) => task.project === project.value?.name) : tasks.value))
// The Hub stats are global; a project page derives its own numbers from its tasks.
const stats = computed(() => (project.value
  ? {
      running: visibleTasks.value.filter((task) => task.status === '在跑').length,
      pending_decision: visibleTasks.value.filter((task) => task.status === '等你决定').length,
      pending_acceptance: visibleTasks.value.filter((task) => task.status === '待验收').length,
      recent_failed: visibleTasks.value.filter((task) => task.status === '失败').length,
    }
  : runtimeProjectStats.value))

function openProjectEnvironment(): void {
  const name = project.value?.environment
  if (name) selectEnvironment(name)
}
</script>

<template>
  <div class="page-head" data-test="view-projects">
    <template v-if="project">
      <h2 data-test="project-detail">项目 · {{ project.name }}</h2>
      <span>{{ visibleTasks.length }} 个任务 · 绑定环境：{{ project.environment || '未绑定' }}</span>
      <span class="sp"></span>
      <button data-test="project-back" @click="openProjects()">← 全部项目</button>
      <button data-test="new-task" @click="openForm('task')">＋ 新建任务</button>
      <button data-test="archive-project" @click="openArchive(project)">归档项目</button>
      <button class="danger" data-test="delete-project" @click="openDelete('project', project.name)">删除项目</button>
    </template>
    <template v-else>
      <h2>项目</h2><span>{{ projects.length }} 个项目 · {{ environments.length }} 个可用环境</span><span class="sp"></span><button data-test="new-project" @click="openForm('project')">＋ 新建项目</button><button data-test="new-task" @click="openForm('task')">＋ 新建任务</button><button data-test="archive-project" @click="openArchive()">归档项目</button>
    </template>
  </div>
  <div class="stat-row" data-test="project-stats"><div class="stat"><b>{{ stats.running }}</b><span>在跑</span></div><div class="stat"><b>{{ stats.pending_decision }}</b><span>等你决定</span></div><div class="stat"><b>{{ stats.pending_acceptance }}</b><span>待验收</span></div><div class="stat"><b>{{ stats.recent_failed }}</b><span>最近失败</span></div></div>
  <div v-if="project" class="panel"><h3>环境绑定</h3><p>项目选择可用环境（单选）；任务继承所选环境的配置与资源 MCP。敏感资源仍按任务授权。</p><p class="meta">当前绑定：{{ project.environment || '未绑定环境' }}</p><button v-if="project.environment" data-test="project-open-environment" @click="openProjectEnvironment">打开环境</button></div>
  <div v-else class="panel"><h3>可用环境</h3><p>项目选择可用环境（单选）；任务继承所选环境的配置与资源 MCP 候选。敏感资源仍按任务授权。</p><label v-for="env in environments" :key="env.name"><input type="radio" name="project-environment" :checked="env.name === currentEnvironment()?.name" @change="selectedEnvironmentName = env.name"> {{ env.name }}</label><p v-if="environments.length === 0" class="meta">还没有环境，请先创建环境。</p><button data-test="manage-environments" @click="show('environments')">管理环境</button></div>
  <div class="board">
    <div v-for="status in ['待办','在跑','等你决定','待验收','失败','完成']" :key="status" class="board-col">
      <h3>{{ status }} <span>{{ visibleTasks.filter((task) => task.status === status).length }}</span></h3>
      <button v-for="task in visibleTasks.filter((task) => task.status === status)" :key="task.id" class="task-card" data-test="task-card" @click="openTask(task)"><b>{{ task.title }}</b><span>{{ task.meta }} · {{ task.id }}</span></button>
    </div>
  </div>
</template>
