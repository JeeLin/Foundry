<script setup lang="ts">
import { injectApp } from '../app-context'

const { environments, environmentRows, environmentTab, selectEnvironmentTab, createEnvAction, deleteEnvAction } = injectApp()
import { ref } from 'vue'
const name = ref('')
const purpose = ref('')

async function submit() {
  if (await createEnvAction(name.value.trim(), purpose.value)) {
    name.value = ''
    purpose.value = ''
  }
}
</script>

<template>
  <div class="view-inner" data-test="view-environments">
    <div class="page-head"><h1>环境</h1><span class="sub">资源与节点的作用域；会话按标签与默认环境落到具体环境</span></div>
    <div class="tabs" role="tablist">
      <button type="button" class="tab" :class="{ on: environmentTab === '' }" data-test="env-tab-all" @click="selectEnvironmentTab('')">全部</button>
      <button v-for="env in environments" :key="env.name" type="button" class="tab" :class="{ on: environmentTab === env.name }" :data-test="`env-tab-${env.name}`" @click="selectEnvironmentTab(env.name)">{{ env.name }}</button>
    </div>
    <div class="pad">
      <div v-for="env in environmentRows" :key="env.name" class="panel" :data-test="`env-pane-${env.name}`">
        <div class="panel-head"><h2>{{ env.name }}</h2><span class="sub">{{ env.purpose || '—' }}</span><span class="sp"></span><button type="button" class="btn btn-sm" :data-test="`env-del-${env.name}`" @click="deleteEnvAction(env.name)">删除环境</button></div>
        <p class="desc">准入：{{ env.admission }} · 节点 {{ env.nodes.length }} 个 · Agent {{ env.agents.length }} 个 · 资源 {{ env.resources.length }} 项</p>
      </div>
      <p v-if="!environmentRows.length" class="hint">暂无环境；先在下面创建第一个环境。</p>
      <div class="panel">
        <h2>新建环境</h2>
        <div class="field"><label>环境名</label><input v-model="name" data-test="env-name-input" placeholder="work" /></div>
        <div class="field"><label>用途</label><input v-model="purpose" data-test="env-purpose-input" placeholder="日常工作机环境" /></div>
        <button type="button" class="btn btn-primary btn-sm" data-test="env-create" :disabled="!name.trim()" @click="submit">创建环境</button>
      </div>
    </div>
  </div>
</template>
