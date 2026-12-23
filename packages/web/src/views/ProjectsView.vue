<script setup lang="ts">
import { injectApp } from '../app-context'

const { runtimeProjectStats, archiveConfirmOpen, environments, projects, tasks, selectedEnvironmentName, show, openForm, openTask, currentEnvironment } = injectApp()
</script>

<template>
  <div class="page-head" data-test="view-projects"><h2>项目</h2><span>{{ projects.length }} 个项目 · {{ environments.length }} 个可用环境</span><span class="sp"></span><button data-test="new-project" @click="openForm('project')">＋ 新建项目</button><button data-test="archive-project" @click="archiveConfirmOpen = true">归档项目</button></div>
  <div class="stat-row" data-test="project-stats"><div class="stat"><b>{{ runtimeProjectStats.running }}</b><span>在跑</span></div><div class="stat"><b>{{ runtimeProjectStats.pending_decision }}</b><span>等你决定</span></div><div class="stat"><b>{{ runtimeProjectStats.pending_acceptance }}</b><span>待验收</span></div><div class="stat"><b>{{ runtimeProjectStats.recent_failed }}</b><span>最近失败</span></div></div>
  <div class="panel"><h3>可用环境</h3><p>项目选择可用环境（单选）；任务继承所选环境的配置与资源 MCP 候选。敏感资源仍按任务授权。</p><label v-for="env in environments" :key="env.name"><input type="radio" name="project-environment" :checked="env.name === currentEnvironment()?.name" @change="selectedEnvironmentName = env.name"> {{ env.name }}</label><p v-if="environments.length === 0" class="meta">还没有环境，请先创建环境。</p><button data-test="manage-environments" @click="show('environments')">管理环境</button></div>
  <div class="board">
    <div v-for="status in ['待办','在跑','待验收','失败']" :key="status" class="board-col">
      <h3>{{ status }} <span>{{ tasks.filter((task) => task.status === status).length }}</span></h3>
      <button v-for="task in tasks.filter((task) => task.status === status)" :key="task.id" class="task-card" data-test="task-card" @click="openTask(task)"><b>{{ task.title }}</b><span>{{ task.meta }} · {{ task.id }}</span></button>
    </div>
  </div>
</template>
