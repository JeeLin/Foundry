<script setup lang="ts">
import { computed } from 'vue'
import { injectApp } from '../app-context'
import { TASK_DECISION_APPROVE, TASK_DECISION_REJECT } from '../model'

const { noticeList, noticeContextText, openNoticeTask, submitTaskDecision, markAllRead } = injectApp()
const pending = computed(() => noticeList.value.filter((notice) => !notice.read))
const archived = computed(() => noticeList.value.filter((notice) => notice.read))
</script>

<template>
  <div class="page-head"><h2>通知</h2><span>审批 / 完成 / 失败 / 系统</span><span class="sp"></span><button data-test="read-all" @click="markAllRead">全部已读</button></div>
  <div class="panel">
    <h3>待处理</h3>
    <p v-if="pending.length === 0" data-test="notifications-empty">暂无通知；任务审批、完成和失败会出现在这里</p>
    <div v-for="notice in pending" :key="notice.id" class="notice" data-test="notice-pending"><span class="chip">{{ notice.kind }}</span><div><b>{{ notice.title }}</b><span>{{ notice.meta }}</span><span class="meta" data-test="notice-context">{{ noticeContextText(notice.context) }}</span></div><span class="sp"></span><button v-if="notice.taskId" data-test="notice-decide" @click="submitTaskDecision(notice, TASK_DECISION_APPROVE)">审批</button><button v-if="notice.taskId" data-test="notice-reject" @click="submitTaskDecision(notice, TASK_DECISION_REJECT)">拒绝</button><button v-if="notice.taskId" data-test="notice-open" @click="openNoticeTask(notice)">查看任务</button></div>
  </div>
  <div class="panel">
    <h3>已读</h3>
    <p class="desc">最近 24 小时的完成、失败与准入通知会折叠在这里。</p>
    <p v-if="archived.length === 0" data-test="notifications-read-empty">暂无已读通知</p>
    <div v-for="notice in archived" :key="notice.id" class="notice archived" data-test="notice-archived"><span class="chip">{{ notice.kind }}</span><div><b>{{ notice.title }}</b><span>{{ notice.meta }}</span></div><span class="sp"></span><button v-if="notice.taskId" data-test="notice-open" @click="openNoticeTask(notice)">查看任务</button></div>
  </div>
</template>
