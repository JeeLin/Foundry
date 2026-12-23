<script setup lang="ts">
import { injectApp } from '../app-context'
import AppDialog from '../components/AppDialog.vue'
import { TASK_ACTION_MERGE, TASK_ACTION_REASSIGN, TASK_ACTION_RERUN, TASK_DECISION_APPROVE, TASK_DECISION_REJECT } from '../model'

const { activeTask, drawerOpen, taskActionOpen, taskActionKind, taskActionForm, decideTask, closeTask, submitTaskAction, openTaskAction, applyTaskAction, openTaskSite } = injectApp()
</script>

<template>
  <div v-if="drawerOpen" class="scrim task-scrim" data-test="task-scrim" @click="closeTask"></div>
  <aside v-if="drawerOpen" class="drawer" data-test="view-task" aria-label="任务详情">
    <div class="drawer-h">
      <h2>{{ activeTask ? `任务 ${activeTask.id} · ${activeTask.title}` : '任务详情' }}</h2>
      <span class="chip">{{ activeTask?.status || '未知' }}</span>
      <button class="x" data-test="close-task" aria-label="关闭抽屉" @click="closeTask">×</button>
    </div>
    <div class="drawer-b" data-test="task-context">
      <p>状态：{{ activeTask?.status || '未知' }}</p>
      <p>约束：{{ activeTask?.meta || '未设置' }}</p>
      <p v-if="activeTask?.fd_acceptance">验收：{{ activeTask.fd_acceptance }}</p>
      <div v-if="activeTask?.why" class="panel" data-test="task-why">
        <h3>为什么失败</h3>
        <p class="danger">{{ activeTask.why }}</p>
      </div>
      <div v-if="activeTask?.fd_step" class="panel">
        <h3>mdflow</h3>
        <p>mdflow · {{ activeTask.fd_step }} · {{ activeTask.fd_review }} · Bugs {{ activeTask.fd_bugs }} · git {{ activeTask.fd_git_ref }}</p>
        <p v-if="activeTask?.fd_report" class="meta">报告 {{ activeTask.fd_report }}</p>
      </div>
      <div class="panel">
        <h3>时间线 / 因果链</h3>
        <p v-if="activeTask?.fd_events" data-test="task-events">{{ activeTask.fd_events }}</p>
        <p v-else>暂无执行事件</p>
      </div>
      <div class="panel">
        <h3>唯一操作面</h3>
        <div class="acts">
          <button data-test="task-reassign" @click="openTaskAction(TASK_ACTION_REASSIGN)">换节点重派</button>
          <button data-test="task-edit" @click="openTaskAction(TASK_ACTION_RERUN)">改任务再跑</button>
          <button data-test="task-open-site" @click="openTaskSite">打开执行现场</button>
          <button class="primary" data-test="task-merge" @click="applyTaskAction(TASK_ACTION_MERGE)">合入</button>
          <button v-if="activeTask" data-test="task-approve" @click="decideTask(activeTask.id, activeTask.title, TASK_DECISION_APPROVE)">审批</button>
          <button v-if="activeTask" data-test="task-reject" @click="decideTask(activeTask.id, activeTask.title, TASK_DECISION_REJECT)">拒绝</button>
        </div>
      </div>
    </div>
  </aside>
  <AppDialog :open="taskActionOpen" kind="confirm" :title="taskActionKind" test="task-action-dialog" @close="taskActionOpen = false">
    <template v-if="taskActionKind === TASK_ACTION_REASSIGN">
      <input v-model="taskActionForm.node" data-test="task-action-node" placeholder="目标节点" />
    </template>
    <template v-else>
      <input v-model="taskActionForm.meta" data-test="task-action-meta" placeholder="约束：节点 / agent" />
      <textarea v-model="taskActionForm.acceptance" data-test="task-action-acceptance" placeholder="验收：done_when"></textarea>
    </template>
    <template #actions>
      <button data-test="task-action-cancel" @click="taskActionOpen = false">取消</button>
      <button class="primary" data-test="task-action-submit" @click="submitTaskAction">保存</button>
    </template>
  </AppDialog>
</template>
