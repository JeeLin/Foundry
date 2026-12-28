<script setup lang="ts">
import { reactive, ref } from 'vue'
import { injectApp } from '../app-context'
import AppDialog from '../components/AppDialog.vue'

const { skills, saveSkillAction, deleteSkillAction } = injectApp()
const editing = ref<string | undefined>(undefined)
const formOpen = ref(false)
const form = reactive({ name: '', body: '' })

function edit(skill?: { name: string; body: string }) {
  editing.value = skill?.name
  form.name = skill?.name ?? ''
  form.body = skill?.body ?? ''
  formOpen.value = true
}

function closeForm() {
  formOpen.value = false
  editing.value = undefined
}

async function submit() {
  const ok = await saveSkillAction({ name: form.name.trim(), body: form.body }, editing.value)
  if (ok) closeForm()
}
</script>

<template>
  <div class="view-inner" data-test="view-skills">
    <div class="page-head"><h1>技能</h1><span class="sub">全局；会话开始时下发并注入 agent</span><span class="sp"></span><button type="button" class="btn btn-sm" data-test="skill-new" @click="edit()">＋ 新建技能</button></div>
    <div class="pad">
      <div class="panel">
        <table class="tbl">
          <thead><tr><th>技能</th><th>作用</th><th></th></tr></thead><tbody>
            <tr v-for="s in skills" :key="s.name" data-test="skill-row"><td class="mono">{{ s.name }}</td><td>{{ s.body }}</td><td><button type="button" class="btn btn-sm" :data-test="`skill-edit-${s.name}`" @click="edit(s)">编辑</button> <button type="button" class="btn btn-sm" :data-test="`skill-del-${s.name}`" @click="deleteSkillAction(s.name)">删除</button></td></tr>
            <tr v-if="!skills.length"><td colspan="3">暂无技能</td></tr>
          </tbody>
        </table>
      </div>
      <AppDialog :open="formOpen" :title="editing ? `编辑技能 ${editing}` : '新建技能'" test="skill-form" @close="closeForm">
        <div class="field"><label>技能名</label><input v-model="form.name" data-test="skill-name-input" /></div>
        <div class="field"><label>正文</label><textarea v-model="form.body" data-test="skill-body-input"></textarea></div>
        <template #actions>
          <button type="button" class="btn" data-test="skill-cancel" @click="closeForm">取消</button>
          <button type="button" class="btn btn-primary" data-test="skill-save" :disabled="!form.name.trim()" @click="submit">保存技能</button>
        </template>
      </AppDialog>
    </div>
  </div>
</template>
