<script setup lang="ts">
import { injectApp } from '../app-context'

const { activeTask, decideTask, show } = injectApp()
</script>

<template>
  <div class="page-head" data-test="view-task"><h2>{{ activeTask ? `任务 ${activeTask.id} · ${activeTask.title}` : '任务详情' }}</h2><span>{{ activeTask ? `状态 ${activeTask.status || '未知'} · ${activeTask.meta || '未设置约束'}` : '未选择任务' }}</span><span class="sp"></span><button data-test="close-task" @click="show('projects')">关闭抽屉</button></div>
  <div class="panel" data-test="task-context"><p>状态：{{ activeTask?.status || '未知' }}</p><p>约束：{{ activeTask?.meta || '未设置' }}</p><p v-if="activeTask?.why">为什么失败：{{ activeTask.why }}</p><p v-if="activeTask?.fd_step">mdflow · {{ activeTask.fd_step }} · {{ activeTask.fd_review }} · Bugs {{ activeTask.fd_bugs }} · git {{ activeTask.fd_git_ref }}</p><p v-if="activeTask?.fd_report">报告 {{ activeTask.fd_report }}</p><h3>时间线 / 因果链</h3><p v-if="activeTask?.fd_events" data-test="task-events">{{ activeTask.fd_events }}</p><p v-else>暂无执行事件</p><h3>操作</h3><div class="acts"><button v-if="activeTask" data-test="task-approve" @click="decideTask(activeTask.id, activeTask.title, '审批')">审批</button><button v-if="activeTask" data-test="task-reject" @click="decideTask(activeTask.id, activeTask.title, '拒绝')">拒绝</button></div></div>
</template>
