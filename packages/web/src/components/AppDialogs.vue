<script setup lang="ts">
import AppDialog from './AppDialog.vue'
import EyeToggle from './EyeToggle.vue'
import { injectApp } from '../app-context'

const { renewOpen, renewPassword, passwordVisible, renewSession } = injectApp()
</script>

<template>
  <AppDialog :open="renewOpen" title="登录已过期" note="输入管理密码续期，当前会话状态保留。" test="renew-dialog" @close="renewOpen = false">
    <div class="field"><div class="field-with-toggle"><input v-model="renewPassword" :type="passwordVisible.renew ? 'text' : 'password'" data-test="renew-password" placeholder="管理密码" /><EyeToggle :visible="passwordVisible.renew" test="toggle-renew" @toggle="passwordVisible.renew = !passwordVisible.renew" /></div></div>
    <template #actions>
      <button type="button" class="btn" data-test="renew-cancel" @click="renewOpen = false">取消</button>
      <button type="button" class="btn btn-primary" data-test="renew-submit" @click="renewSession">续期</button>
    </template>
  </AppDialog>
</template>
