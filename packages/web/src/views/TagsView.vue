<script setup lang="ts">
import { reactive, ref } from 'vue'
import { injectApp } from '../app-context'
import { NODE_ONLINE } from '../model'

const { tags, environments, runtimeNodes, saveTagAction, deleteTagAction } = injectApp()
const editing = ref<string | undefined>(undefined)
const form = reactive({ name: '', environments: [] as string[], node_selector: '', defaults: '' })

function edit(tag: { name: string; environments: string[]; node_selector: string; defaults: string } | null) {
  editing.value = tag?.name
  form.name = tag?.name ?? ''
  form.environments = tag ? [...tag.environments] : []
  form.node_selector = tag?.node_selector ?? ''
  form.defaults = tag?.defaults ?? ''
}

function toggleEnv(name: string) {
  const index = form.environments.indexOf(name)
  if (index >= 0) form.environments.splice(index, 1)
  else form.environments.push(name)
}

function nodeHint(tag: { environments: string[]; node_selector: string }): string {
  const matched = runtimeNodes.value.filter((node) => {
    const inEnv = !tag.environments.length || tag.environments.includes(node.environment)
    const selector = tag.node_selector.trim()
    return inEnv && (!selector || node.tags.some((t) => t.includes(selector)))
  })
  const online = matched.filter((node) => node.status === NODE_ONLINE).length
  return matched.length && !online ? '0 个节点在线' : `${online} 个节点可接`
}

async function submit() {
  const ok = await saveTagAction({ name: form.name.trim(), environments: form.environments, node_selector: form.node_selector, defaults: form.defaults }, editing.value)
  if (ok) edit(null)
}
</script>

<template>
  <div class="view-inner" data-test="view-tags">
    <div class="page-head"><h1>标签</h1><span class="sub">全局；标签决定会话可落的环境范围、节点筛选与默认做法</span><span class="sp"></span><button type="button" class="btn btn-sm" data-test="tag-new" @click="edit(null)">＋ 新建标签</button></div>
    <div class="pad">
      <div class="panel">
        <table class="tbl">
          <thead><tr><th>标签</th><th>可选环境</th><th>节点筛选</th><th>默认做法</th><th>可接节点</th><th></th></tr></thead>
          <tbody>
            <tr v-for="tag in tags" :key="tag.name" data-test="tag-row"><td class="mono"># {{ tag.name }}</td><td>{{ tag.environments.join(' / ') || '全部环境' }}</td><td>{{ tag.node_selector || '—' }}</td><td>{{ tag.defaults || '—' }}</td><td class="hint" :data-test="`tag-hint-${tag.name}`">{{ nodeHint(tag) }}</td><td><button type="button" class="btn btn-sm" :data-test="`tag-edit-${tag.name}`" @click="edit(tag)">编辑</button> <button type="button" class="btn btn-sm" :data-test="`tag-del-${tag.name}`" @click="deleteTagAction(tag.name)">删除</button></td></tr>
            <tr v-if="!tags.length"><td colspan="6">暂无标签；不贴标签的会话落到默认环境</td></tr>
          </tbody>
        </table>
      </div>
      <div class="panel">
        <h2>{{ editing ? `编辑标签 ${editing}` : '新建 / 编辑标签' }}</h2>
        <div class="field"><label>标签名（全局唯一）</label><input v-model="form.name" data-test="tag-name-input" /></div>
        <div class="field"><label>可选环境（不勾表示全部）</label><div class="tag-row"><button v-for="env in environments" :key="env.name" type="button" class="chip" :class="{ accent: form.environments.includes(env.name) }" :data-test="`tag-env-${env.name}`" @click="toggleEnv(env.name)">{{ env.name }}</button></div></div>
        <div class="field"><label>节点筛选（匹配节点标签子串）</label><input v-model="form.node_selector" data-test="tag-selector-input" /></div>
        <div class="field"><label>默认做法（技能、约束摘要）</label><input v-model="form.defaults" data-test="tag-defaults-input" /></div>
        <button type="button" class="btn btn-primary btn-sm" data-test="tag-save" :disabled="!form.name.trim()" @click="submit">保存标签</button>
      </div>
    </div>
  </div>
</template>
