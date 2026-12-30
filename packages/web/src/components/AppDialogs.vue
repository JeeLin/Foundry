<script setup lang="ts">
import AppDialog from './AppDialog.vue'
import EyeToggle from './EyeToggle.vue'
import { injectApp } from '../app-context'

const { renewOpen, renewPassword, passwordVisible, renewSession, archiveProjectTarget, confirmArchiveProject, deleteSessionTarget, confirmDeleteSession } = injectApp()
</script>

<template>
  <AppDialog :open="renewOpen" title="登录已过期" note="输入管理密码续期，当前会话状态保留。" test="renew-dialog" @close="renewOpen = false">
    <div class="field"><div class="field-with-toggle"><input v-model="renewPassword" :type="passwordVisible.renew ? 'text' : 'password'" data-test="renew-password" placeholder="管理密码" /><EyeToggle :visible="passwordVisible.renew" test="toggle-renew" @toggle="passwordVisible.renew = !passwordVisible.renew" /></div></div>
    <template #actions>
      <button type="button" class="btn" data-test="renew-cancel" @click="renewOpen = false">取消</button>
      <button type="button" class="btn btn-primary" data-test="renew-submit" @click="renewSession">续期</button>
    </template>
  </AppDialog>
  <AppDialog :open="!!archiveProjectTarget" title="归档项目" kind="warning" test="project-archive-confirm" @close="archiveProjectTarget = null">
    <p class="dialog-note" data-test="project-archive-note">{{ archiveProjectTarget && archiveProjectTarget.running_count ? `该项目有 ${archiveProjectTarget.running_count} 个会话正在执行，归档不会中断执行。确认归档？` : '归档后项目及其会话会从列表、左栏与收件箱隐藏，可随时恢复。确认归档？' }}</p>
    <template #actions>
      <button type="button" class="btn" data-test="project-archive-cancel" @click="archiveProjectTarget = null">取消</button>
      <button type="button" class="btn btn-primary" data-test="project-archive-submit" @click="confirmArchiveProject">确认归档</button>
    </template>
  </AppDialog>
  <AppDialog :open="!!deleteSessionTarget" title="删除会话" kind="danger" test="session-delete-confirm" close-test="session-delete-cancel" @close="deleteSessionTarget = null">
    <p class="dialog-note" data-test="session-delete-note">删除后不可恢复：将永久移除会话「{{ deleteSessionTarget?.title }}」的记录、事件、步骤、附件，并清理节点上的会话工作目录（含 .foundry/attachments）。确认删除？</p>
    <template #actions>
      <button type="button" class="btn" data-test="session-delete-cancel-btn" @click="deleteSessionTarget = null">取消</button>
      <button type="button" class="btn btn-primary" data-test="session-delete-submit" @click="confirmDeleteSession">确认删除</button>
    </template>
  </AppDialog>
</template>
