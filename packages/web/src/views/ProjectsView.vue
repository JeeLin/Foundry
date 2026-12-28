<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue'
import { injectApp } from '../app-context'
import AppDialog from '../components/AppDialog.vue'
import type { Project, ProjectInput } from '../api'

const {
  projects,
  environments,
  gitPlatforms,
  providers,
  skills,
  sessionOptions,
  showArchivedProjects,
  openProject,
  openProjectForm,
  closeProjectForm,
  projectFormOpen,
  editingProjectId,
  saveProjectAction,
  askArchiveProject,
  restoreProjectAction,
} = injectApp()

const showArchived = showArchivedProjects
const formError = ref('')
const agentOptions = computed(() => sessionOptions.value?.agents ?? [])
const selectedSkills = computed(() => form.skills.split(',').map((item) => item.trim()).filter(Boolean))
const modelOptions = computed(() => {
  const selected = providers.value.find((provider) => provider.name === form.provider)
  const names = selected ? selected.models : providers.value.flatMap((provider) => provider.models)
  const list = [...names]
  if (form.model && !list.includes(form.model)) list.push(form.model)
  return list
})
const form = reactive({
  name: '',
  environments: [] as string[],
  git_platform_id: '',
  git_repo: '',
  base_branch: 'main',
  agent: '',
  provider: '',
  model: '',
  skills: '',
  merge_strategy: 'pr_manual',
})

const visibleProjects = computed(() => (showArchived.value ? projects.value : projects.value.filter((project) => !project.archived)))
const editingName = computed(() => projects.value.find((project) => project.id === editingProjectId.value)?.name ?? '')

function resetForm(): void {
  formError.value = ''
  form.name = ''
  form.environments = environments.value.length ? [environments.value[0].name] : []
  form.git_platform_id = ''
  form.git_repo = ''
  form.base_branch = 'main'
  form.agent = ''
  form.provider = ''
  form.model = ''
  form.skills = ''
  form.merge_strategy = 'pr_manual'
}

function loadForm(): void {
  const current = editingProjectId.value ? projects.value.find((project) => project.id === editingProjectId.value) : undefined
  if (!current) {
    resetForm()
    return
  }
  formError.value = ''
  form.name = current.name
  form.environments = [...current.environments]
  form.git_platform_id = current.git_platform_id
  form.git_repo = current.git_repo
  form.base_branch = current.base_branch || 'main'
  form.agent = current.defaults.agent
  form.provider = current.defaults.provider
  form.model = current.defaults.model
  form.skills = current.defaults.skills
  form.merge_strategy = current.merge_strategy || 'pr_manual'
}

watch([projectFormOpen, editingProjectId, projects], () => {
  if (projectFormOpen.value) loadForm()
}, { immediate: true })

function toggleEnv(name: string): void {
  form.environments = form.environments.includes(name) ? form.environments.filter((env) => env !== name) : [...form.environments, name]
}

function toggleSkill(name: string): void {
  const next = selectedSkills.value.includes(name)
    ? selectedSkills.value.filter((item) => item !== name)
    : [...selectedSkills.value, name]
  form.skills = next.join(', ')
}

function onProviderChange(): void {
  if (form.model && !modelOptions.value.includes(form.model)) form.model = ''
}

function startNew(): void {
  openProjectForm()
  if (!projectFormOpen.value) return
  loadForm()
}

function startEdit(project: Project): void {
  openProjectForm(project.id)
}

async function submit(): Promise<void> {
  formError.value = ''
  if (!form.name.trim()) {
    formError.value = '请填写项目名称'
    return
  }
  if (!form.environments.length) {
    formError.value = '至少选择 1 个环境'
    return
  }
  const input: ProjectInput = {
    name: form.name.trim(),
    environments: [...form.environments],
    git_platform_id: form.git_platform_id,
    git_repo: form.git_repo.trim(),
    base_branch: form.base_branch.trim() || 'main',
    defaults: { agent: form.agent.trim(), provider: form.provider.trim(), model: form.model.trim(), skills: form.skills.trim() },
    merge_strategy: form.merge_strategy,
  }
  const error = await saveProjectAction(editingProjectId.value, input)
  if (error) {
    formError.value = error
    return
  }
  closeProjectForm()
}
</script>

<template>
  <div class="view-inner" data-test="view-projects">
    <div class="page-head">
      <h1>项目</h1><span class="sub">组织会话、绑定多环境与 Git 仓库；项目只归档不删除</span><span class="sp"></span>
      <label class="hint"><input v-model="showArchived" type="checkbox" data-test="project-show-archived" /> 显示已归档</label>
      <button type="button" class="btn btn-sm" data-test="project-new" @click="startNew">＋ 新建项目</button>
    </div>
    <div class="pad">
      <div class="panel">
        <div class="panel-head"><h2>全部项目</h2></div>
        <table class="tbl tbl-top">
          <thead><tr><th>项目</th><th>环境</th><th>Git 仓库 / 基线</th><th>合入</th><th>会话</th><th></th></tr></thead>
          <tbody>
            <tr v-for="project in visibleProjects" :key="project.id" :data-test="`project-row-${project.id}`" @click="openProject(project.id)">
              <td><b>{{ project.name }}</b><span v-if="project.archived" class="chip" data-test="project-archived-badge">已归档</span></td>
              <td><span v-for="env in project.environments" :key="env" class="chip accent">{{ env }}</span></td>
              <td><span v-if="project.git_repo" class="mono">{{ project.git_repo }} · {{ project.base_branch }}</span><span v-else class="hint">未绑定 Git 仓库</span></td>
              <td>{{ project.merge_strategy || 'pr_manual' }}</td>
              <td><span v-if="project.running_count" class="chip">在跑 {{ project.running_count }}</span><span v-if="project.pending_count" class="chip warn">待处理 {{ project.pending_count }}</span></td>
              <td class="act">
                <template v-if="project.archived">
                  <button type="button" class="btn btn-sm" :data-test="`project-restore-${project.id}`" @click.stop="restoreProjectAction(project.id)">恢复</button>
                </template>
                <template v-else>
                  <button type="button" class="btn btn-sm btn-primary" :data-test="`project-open-${project.id}`" @click.stop="openProject(project.id)">看板</button>
                  <button type="button" class="btn btn-sm" :data-test="`project-edit-${project.id}`" @click.stop="startEdit(project)">编辑</button>
                  <button type="button" class="btn btn-sm" :data-test="`project-archive-${project.id}`" @click.stop="askArchiveProject(project)">归档</button>
                </template>
              </td>
            </tr>
            <tr v-if="!visibleProjects.length"><td colspan="6">暂无项目；点「新建项目」创建一个</td></tr>
          </tbody>
        </table>
      </div>
      <AppDialog :open="projectFormOpen" :title="editingProjectId ? `编辑项目 ${editingName}` : '新建项目'" test="project-form" @close="closeProjectForm">
        <div class="grid2">
          <div class="field"><label>名称（全局唯一）</label><input v-model="form.name" data-test="project-name-input" /></div>
          <div class="field">
            <label>环境（多选，至少 1 个）</label>
            <div class="sel-row">
              <label
                v-for="env in environments"
                :key="env.name"
                class="chip"
                :class="{ accent: form.environments.includes(env.name) }"
              >
                <input type="checkbox" :checked="form.environments.includes(env.name)" :data-test="`project-env-${env.name}`" @change="toggleEnv(env.name)" /> {{ env.name }}
              </label>
            </div>
          </div>
          <div class="field"><label>Git 平台</label><select v-model="form.git_platform_id" data-test="project-git-platform-select"><option value="">不绑定 Git 平台</option><option v-for="platform in gitPlatforms" :key="platform.id" :value="platform.id">{{ platform.name }}</option></select></div>
          <div class="field"><label>Git 仓库</label><input v-model="form.git_repo" data-test="project-git-repo-input" placeholder="owner/repo" /></div>
          <div class="field"><label>基线分支</label><input v-model="form.base_branch" data-test="project-base-branch-input" /></div>
          <div class="field"><label>合入方式</label><select v-model="form.merge_strategy" data-test="project-merge-strategy-select"><option value="pr_manual">pr_manual（手动合并 PR）</option><option value="pr_auto">pr_auto（自动合并 PR）</option><option value="local_merge">local_merge（本地直接合入并推送）</option></select></div>
          <div class="field"><label>默认 Agent</label><select v-model="form.agent" data-test="project-default-agent"><option value="">不指定</option><option v-for="agent in agentOptions" :key="agent" :value="agent">{{ agent }}</option></select></div>
          <div class="field"><label>默认提供商</label><select v-model="form.provider" data-test="project-default-provider" @change="onProviderChange"><option value="">不指定</option><option v-for="provider in providers" :key="provider.name" :value="provider.name">{{ provider.name }}</option></select></div>
          <div class="field"><label>默认模型</label><select v-model="form.model" data-test="project-default-model"><option value="">不指定</option><option v-for="model in modelOptions" :key="model" :value="model">{{ model }}</option></select></div>
          <div class="field">
            <label>默认技能（多选）</label>
            <div class="sel-row" data-test="project-default-skills">
              <span v-if="!skills.length" class="hint">暂无技能；可先在「技能」页创建</span>
              <label v-for="skill in skills" :key="skill.name" class="chip" :class="{ accent: selectedSkills.includes(skill.name) }">
                <input type="checkbox" :checked="selectedSkills.includes(skill.name)" :data-test="`project-default-skill-${skill.name}`" @change="toggleSkill(skill.name)" /> {{ skill.name }}
              </label>
            </div>
          </div>
        </div>
        <p v-if="formError" class="err" data-test="project-form-error">{{ formError }}</p>
        <template #actions>
          <button type="button" class="btn" data-test="project-cancel" @click="closeProjectForm">取消</button>
          <button type="button" class="btn btn-primary" data-test="project-save" @click="submit">保存项目</button>
        </template>
      </AppDialog>
    </div>
  </div>
</template>
