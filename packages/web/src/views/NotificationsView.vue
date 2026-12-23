<script setup lang="ts">
import { injectApp } from '../app-context'

const { noticeList, noticeContextText, openNoticeTask, submitTaskDecision, markAllRead } = injectApp()
</script>

<template>
  <div class="page-head"><h2>通知</h2><span>审批 / 完成 / 失败 / 系统</span><span class="sp"></span><button data-test="read-all" @click="markAllRead">全部已读</button></div>
  <div class="panel"><h3>待处理</h3><p v-if="noticeList.length === 0" data-test="notifications-empty">暂无通知；任务审批、完成和失败会出现在这里</p><div v-for="notice in noticeList" :key="notice.title" class="notice"><span class="chip">{{ notice.kind }}</span><div><b>{{ notice.title }}</b><span>{{ notice.meta }}</span><span class="meta" data-test="notice-context">{{ noticeContextText(notice.context) }}</span></div><button v-if="notice.taskId" data-test="notice-decide" @click="submitTaskDecision(notice, '审批')">审批</button><button v-if="notice.taskId" data-test="notice-reject" @click="submitTaskDecision(notice, '拒绝')">拒绝</button><button data-test="notice-open" @click="openNoticeTask(notice)">查看任务</button></div></div>
</template>
