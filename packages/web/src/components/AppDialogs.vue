<script setup lang="ts">
import EyeToggle from './EyeToggle.vue'
import { injectApp } from '../app-context'
import AppDialog from './AppDialog.vue'
import { ADMISSION_MANUAL, ADMISSION_ONE_TIME, MCP_READ_ONLY, MCP_READ_WRITE } from '../model'

const { shortcutKeys, shortcutsOpen, renewOpen, logoutConfirmOpen, renewPassword, formData, formTitles, resourceForm, resourceKinds, editingResource, passwordVisible, copyTarget, activeForm, actionTitle, actionNote, actionOpen, actionKind, actionInput, archiveConfirmOpen, deleteConfirmOpen, deleteTarget, environments, projects, closeForm, closeShortcuts, closeArchiveConfirm, closeLogoutConfirm, currentEnvironment, submitForm, submitFormAndOpen, submitting, closeAction, submitAction, submitRenew, deferRenew, confirmLogout, archiveProject, confirmDelete } = injectApp()

// Kind is metadata the Agent side reads to pick its tooling; Hub never connects.
const resourceKindHints: Record<string, string> = {
  SSH: 'SSH 远程主机：地址填 host:port 或 user@host，凭据只保存引用。',
  SQL: '通用 SQL 数据库：地址填连接串，如 postgres://user@host:5432/db；Agent 用通用 SQL 工具。',
  MySQL: 'MySQL / MariaDB 专用：地址填 mysql://user@host:3306/db（默认端口 3306）；Agent 用 MySQL 工具。',
  Redis: 'Redis：地址填 host:port 或 redis://host:6379。',
  S3: 'S3 / 对象存储：地址填 s3://bucket 或 https://endpoint/bucket。',
  Files: '文件目录：地址填节点上的绝对路径。',
}
</script>

<template>
  <AppDialog :open="activeForm !== ''" kind="info" :title="activeForm === 'resource' ? `${editingResource ? '编辑资源' : '新建资源'} · ${formData.environment || currentEnvironment()?.name || '未创建环境'}` : activeForm === 'tab' ? `新建连接 · ${formData.kind}` : formTitles[activeForm]" test="form-dialog" @close="closeForm">
    <input v-if="activeForm !== 'resource'" v-model="formData.name" data-test="form-name" :placeholder="activeForm === 'bin' ? 'bin 路径' : activeForm === 'task' ? '目标：要完成什么' : '名称'" />
    <template v-if="activeForm === 'environment'">
      <select v-model="formData.admission" data-test="form-admission"><option>{{ ADMISSION_ONE_TIME }}</option><option>{{ ADMISSION_MANUAL }}</option></select>
      <input v-model="formData.purpose" data-test="form-purpose" placeholder="用途（可选），如：团队日常开发" />
    </template>
    <template v-if="activeForm === 'task'">
      <select v-model="formData.project" data-test="form-task-project"><option v-for="project in projects" :key="project.name" :value="project.name">{{ project.name }}</option></select>
      <input v-model="formData.meta" data-test="form-task-meta" placeholder="约束：节点 / agent" />
      <textarea v-model="formData.acceptance" data-test="form-task-acceptance" placeholder="验收：done_when"></textarea>
      <p class="hint">任务进入「待办」看板，由项目所选环境的配置与资源 MCP 执行。</p>
    </template>
    <template v-if="activeForm === 'resource'">
      <input v-model="resourceForm.name" data-test="resource-name" placeholder="资源名称" />
      <select v-model="resourceForm.fd_kind" data-test="resource-kind"><option v-for="kind in resourceKinds" :key="kind" :value="kind">{{ kind }}</option></select>
      <p class="hint" data-test="resource-kind-hint">{{ resourceKindHints[resourceForm.fd_kind] ?? '填写连接地址；凭据只保存引用。' }}</p>
      <input v-model="resourceForm.address" data-test="resource-address" placeholder="地址（host:port / URL / 路径）" />
      <input v-model="resourceForm.fd_username" data-test="resource-username" placeholder="用户名（可选）" />
      <input v-model="resourceForm.fd_credential_ref" data-test="resource-credential" placeholder="凭据引用，如 ssh-main / env:MYSQL_PASSWORD" />
      <p class="hint">凭据只保存引用；明文密码留在节点侧，不进入 Hub，也不进入 Agent 上下文。</p>
      <label class="check-row"><input v-model="resourceForm.mcp" type="checkbox" data-test="resource-mcp" />作为 MCP 暴露给 Agent</label>
      <label class="check-row"><input v-model="resourceForm.fd_sensitive" type="checkbox" data-test="resource-sensitive" />敏感资源，需任务授权</label>
      <input v-model="resourceForm.fd_task_grants" data-test="resource-grants" placeholder="授权任务 ID，逗号分隔" />
      <select v-model="resourceForm.mode" data-test="resource-mode"><option>{{ MCP_READ_ONLY }}</option><option>{{ MCP_READ_WRITE }}</option></select>
    </template>
    <select v-if="activeForm === 'project' || activeForm === 'session' || activeForm === 'tab'" v-model="formData.environment" data-test="form-environment"><option value="">{{ activeForm === 'project' ? `默认：${currentEnvironment()?.name ?? '未创建环境'}` : '自动选择环境' }}</option><option v-for="environment in environments" :key="environment.name" :value="environment.name">{{ environment.name }}</option></select>
    <select v-if="activeForm === 'tab'" v-model="formData.kind" data-test="form-kind"><option>Agent</option><option v-for="kind in resourceKinds" :key="kind" :value="kind">{{ kind }}</option></select>
    <select v-if="activeForm === 'session' || (activeForm === 'tab' && formData.kind === 'Agent')" v-model="formData.agent" data-test="form-agent"><option>自动选择</option><option>opencode</option><option>goose</option><option>dsh</option></select>
    <p v-if="activeForm === 'session'" class="hint">会话由所选节点上的 Agent 承载；创建后会在工作区打开一个标签。</p>
    <template #actions>
      <button data-test="form-cancel" @click="closeForm">取消</button>
      <button class="primary" data-test="form-submit" :disabled="submitting" @click="submitForm">{{ activeForm === 'environment' || activeForm === 'resource' ? '保存' : activeForm === 'task' ? '创建任务' : '创建' }}</button>
      <button v-if="activeForm === 'session'" data-test="form-submit-open" :disabled="submitting" @click="submitFormAndOpen">创建并对话</button>
    </template>
  </AppDialog>
  <AppDialog :open="actionOpen" kind="confirm" :title="actionTitle" :note="actionNote" test="action-dialog" @close="closeAction()">
    <input v-if="actionKind === 'copy-environment'" v-model="copyTarget" data-test="copy-name" placeholder="新环境名称" />
    <input v-if="actionKind === 'copy-config'" v-model="copyTarget" data-test="copy-source" placeholder="源环境" />
    <input v-if="actionKind === 'rename-project'" v-model="actionInput" data-test="action-name" placeholder="项目名称" />
    <input v-if="actionKind === 'grant-resource'" v-model="actionInput" data-test="action-grant-task" placeholder="任务 ID，如 #42" />
    <template #actions>
      <button data-test="action-cancel" @click="closeAction()">取消</button>
      <button class="primary" data-test="action-submit" @click="submitAction">确定</button>
    </template>
  </AppDialog>
  <AppDialog :open="archiveConfirmOpen" kind="danger" title="归档项目" note="归档后项目不再出现在默认列表，失败归因、历史任务和审计仍保留。" test="archive-confirm" @close="closeArchiveConfirm">
    <template #actions>
      <button data-test="archive-cancel" @click="closeArchiveConfirm">取消</button>
      <button class="danger" data-test="archive-submit" @click="archiveProject">确认归档</button>
    </template>
  </AppDialog>
  <AppDialog :open="deleteConfirmOpen" kind="danger" :title="deleteTarget ? `删除${deleteTarget.kind === 'project' ? '项目' : '环境'} · ${deleteTarget.name}` : '确认删除'" :note="deleteTarget?.kind === 'project' ? '项目下的任务会一并删除；通知与审计历史保留。' : '环境的资源与配置会一并删除；仍有项目使用该环境时无法删除。'" test="delete-confirm" @close="deleteConfirmOpen = false">
    <template #actions>
      <button data-test="delete-cancel" @click="deleteConfirmOpen = false">取消</button>
      <button class="danger" data-test="delete-submit" @click="confirmDelete">确认删除</button>
    </template>
  </AppDialog>
  <AppDialog :open="shortcutsOpen" kind="info" title="快捷键" note="常用导航、新建与资源打开操作都可由键盘完成；危险操作仍需二次确认。" test="shortcuts-dialog" @close="closeShortcuts">
    <table class="tbl"><thead><tr><th>按键</th><th>动作</th><th>说明</th></tr></thead><tbody><tr v-for="item in shortcutKeys" :key="item.keys"><td class="mono">{{ item.keys }}</td><td>{{ item.action }}</td><td>{{ item.note }}</td></tr></tbody></table>
    <p class="hint">退出不可由快捷键触发，只能从底部「更多」→「退出」并确认。</p>
    <template #actions>
      <button class="primary" data-test="shortcuts-close" @click="closeShortcuts">关闭</button>
    </template>
  </AppDialog>
  <AppDialog :open="renewOpen" kind="warning" title="登录已过期" note="Web 会话已过期。输入管理密码继续当前工作；稍后可在设置中续期。" test="renew-dialog" close-test="renew-close" @close="deferRenew">
    <label>管理密码</label>
    <div class="field-with-toggle"><input v-model="renewPassword" :type="passwordVisible.renew ? 'text' : 'password'" data-test="renew-password" placeholder="密码" autocomplete="current-password" /><EyeToggle :visible="passwordVisible.renew" test="renew-password-toggle" @toggle="passwordVisible.renew = !passwordVisible.renew" /></div>
    <p class="dialog-note">单用户自托管模式</p>
    <template #actions>
      <button data-test="renew-later" @click="deferRenew">稍后</button>
      <button class="primary" data-test="renew-submit" @click="submitRenew">续期</button>
    </template>
  </AppDialog>
  <AppDialog :open="logoutConfirmOpen" kind="confirm" title="退出登录" note="退出后会回到登录页。" test="logout-confirm" @close="closeLogoutConfirm">
    <template #actions>
      <button data-test="logout-cancel" @click="closeLogoutConfirm">取消</button>
      <button class="primary" data-test="logout-submit" @click="confirmLogout">确认退出</button>
    </template>
  </AppDialog>
</template>
