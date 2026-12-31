<script setup lang="ts">
import { computed } from 'vue'
import { injectApp } from '../app-context'

const {
  prompt,
  sel,
  openSel,
  sessionOptions,
  preview,
  canSend,
  composeError,
  nodePreviewText,
  modelPreviewText,
  toggleSel,
  pick,
  onPromptKey,
  submitPrompt,
  composeAttachments,
  onComposeFiles,
  onComposeDrop,
  removeComposeAttachment,
  uploading,
} = injectApp()

const selectedProject = computed(() => sessionOptions.value?.projects.find((project) => project.id === sel.project))
const projectLabel = computed(() => selectedProject.value?.name || '无项目')
const environmentCandidates = computed(() => {
  const all = sessionOptions.value?.environments ?? []
  const project = selectedProject.value
  return project ? all.filter((env) => project.environments.includes(env)) : all
})
const showEnvironment = computed(() => environmentCandidates.value.length > 1)
</script>

<template>
  <div class="compose" data-test="view-chat">
    <div class="compose-inner">
      <h1>要做什么？</h1>
      <p class="lead">选好 Agent、模型和项目（可选）就能开始；不选项目就落到默认环境「{{ sessionOptions?.default_environment || '未设置' }}」。各项默认记住上次选择。</p>
      <div class="composer" data-test="composer" @dragover.prevent @drop="onComposeDrop">
        <textarea v-model="prompt" data-test="prompt-input" placeholder="写下要做的事…" @keydown="onPromptKey"></textarea>
        <div v-if="composeAttachments.length" class="attachment-row" data-test="compose-attachments">
          <span v-for="(attachment, index) in composeAttachments" :key="`${attachment.name}-${index}`" class="attachment-chip" data-test="compose-attachment">
            {{ attachment.name }} <small>{{ Math.max(1, Math.ceil(attachment.size / 1024)) }} KB</small>
            <button type="button" data-test="remove-compose-attachment" title="移除附件" @click.stop="removeComposeAttachment(index)">×</button>
          </span>
        </div>
        <p v-if="uploading" class="hint" data-test="compose-uploading">附件上传中…</p>
        <div class="sel-row">
          <div class="sel" :class="{ open: openSel === 'agent' }" data-sel="agent">
            <button type="button" data-test="sel-agent-btn" @click.stop="toggleSel('agent')"><span class="k">Agent</span><b>{{ sel.agent || '未选' }}</b>▾</button>
            <div class="menu" data-options="agent">
              <button v-for="agent in sessionOptions?.agents ?? []" :key="agent" type="button" :class="{ on: sel.agent === agent }" :data-test="`opt-agent-${agent}`" @click.stop="pick('agent', agent)">{{ agent }}</button>
              <div class="note">从会话可落到的节点里挑；不可用的不会出现</div>
            </div>
          </div>
          <div class="sel" :class="{ open: openSel === 'model' }" data-sel="model">
            <button type="button" data-test="sel-model-btn" @click.stop="toggleSel('model')"><span class="k">模型</span><b>{{ modelPreviewText }}</b>▾</button>
            <div class="menu" data-options="model">
              <template v-for="provider in sessionOptions?.providers ?? []" :key="provider.name">
                <button v-for="model in provider.models" :key="`${provider.name}-${model}`" type="button" :class="{ on: sel.model === model && sel.provider === provider.name }" :data-test="`opt-model-${provider.name}-${model}`" @click.stop="pick('model', model, provider.name)">{{ provider.name }} · {{ model }}</button>
              </template>
              <button type="button" :class="{ on: !sel.model }" data-test="opt-model-default" @click.stop="pick('model', '', '')">使用该 agent 的默认</button>
              <div class="note">凭据随会话下发给落点节点，不落 node 库</div>
            </div>
          </div>
          <div class="sel" :class="{ open: openSel === 'project' }" data-sel="project">
            <button type="button" data-test="sel-project-btn" @click.stop="toggleSel('project')"><span class="k">项目</span><b>{{ projectLabel }}</b>▾</button>
            <div class="menu" data-options="project">
              <button type="button" :class="{ on: sel.project === '' }" data-test="opt-project-none" @click.stop="pick('project', '')">无项目 <span class="hint">落默认环境 {{ sessionOptions?.default_environment || '—' }}</span></button>
              <button v-for="project in sessionOptions?.projects ?? []" :key="project.id" type="button" :class="{ on: sel.project === project.id }" :data-test="`opt-project-${project.id}`" @click.stop="pick('project', project.id)">{{ project.name }} <span class="hint">{{ project.environments.join(' / ') }}<template v-if="project.git_repo"> · {{ project.git_repo }} · {{ project.base_branch }}</template><template v-if="project.defaults_text"> · {{ project.defaults_text }}</template></span></button>
              <div class="note">项目可留空；选中后按项目环境过滤节点，并预填默认做法</div>
            </div>
          </div>
          <div v-if="showEnvironment" class="sel" :class="{ open: openSel === 'environment' }" data-sel="environment">
            <button type="button" data-test="sel-environment-btn" @click.stop="toggleSel('environment')"><span class="k">落点</span><b>{{ sel.environment || '自动' }}</b>▾</button>
            <div class="menu" data-options="environment">
              <button type="button" :class="{ on: !sel.environment }" data-test="opt-environment-auto" @click.stop="pick('environment', '')">自动</button>
              <button v-for="env in environmentCandidates" :key="env" type="button" :class="{ on: sel.environment === env }" :data-test="`opt-environment-${env}`" @click.stop="pick('environment', env)">{{ env }}</button>
              <div class="note">项目对应多个环境时，在这里选择会话落点</div>
            </div>
          </div>
          <div class="sel" :class="{ open: openSel === 'node' }" data-sel="node">
            <button type="button" data-test="sel-node-btn" @click.stop="toggleSel('node')"><span class="k">节点</span><b>{{ sel.node || '自动' }}</b>▾</button>
            <div class="menu" data-options="node">
              <button type="button" :class="{ on: !sel.node || sel.node === '自动' }" data-test="opt-node-auto" @click.stop="pick('node', '自动')">自动</button>
              <button v-for="node in sessionOptions?.nodes ?? []" :key="node.name" type="button" :class="{ on: sel.node === node.name }" :data-test="`opt-node-${node.name}`" @click.stop="pick('node', node.name)">{{ node.name }}（{{ node.environment }}）</button>
              <div class="note">手动节点必须在落点环境内且能跑该 Agent</div>
            </div>
          </div>
        </div>
        <div class="preview" data-test="preview">
          <template v-if="preview">
            <span>将落到</span><b>{{ preview.can_submit ? preview.environment : '—' }}</b><span>·</span><span>节点</span><b>{{ preview.can_submit ? nodePreviewText : '无' }}</b><span>·</span><span>项目</span><b>{{ projectLabel }}</b>
            <template v-if="preview.git_repo"><span>·</span><span>仓库</span><b>{{ preview.git_repo }}</b><span>·</span><span>基线</span><b>{{ preview.base_branch }}</b></template>
            <template v-if="preview.branch_prefix"><span>·</span><span>分支前缀</span><b>{{ preview.branch_prefix }}</b></template>
            <span>·</span><span>agent</span><b>{{ sel.agent || '默认' }}</b><span>·</span><span>模型</span><b>{{ modelPreviewText }}</b>
            <span v-if="preview.defaults">·</span><span v-if="preview.defaults">默认做法：{{ preview.defaults }}</span>
            <span v-if="!preview.can_submit" class="bad">无法提交：{{ preview.reason }}</span>
          </template>
        </div>
        <div class="err" data-test="compose-err">{{ composeError }}</div>
        <div class="composer-foot">
          <label class="btn btn-ghost btn-sm attach-label" data-test="attach-file">＋ 附件<input data-test="compose-file-input" type="file" multiple accept="image/*,text/plain,text/markdown,text/csv,application/json,application/pdf" @change="onComposeFiles" /></label>
          <span class="hint shortcut-hint">Enter 发送 · Shift+Enter 换行</span><span class="sp"></span>
          <button class="btn btn-primary btn-sm" type="button" data-test="send-prompt" :disabled="!canSend" @click="submitPrompt">发送</button>
        </div>
      </div>
      <p class="hint hint-block">开始时会带上：全局的技能与规则、选择的提供商与凭据、会话所在环境的资源。资源只在对话里用，不会自动变成提示词。</p>
    </div>
  </div>
</template>
