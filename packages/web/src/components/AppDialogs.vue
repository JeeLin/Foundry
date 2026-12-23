<script setup lang="ts">
import { injectApp } from '../app-context'

const { shortcutKeys, shortcutsOpen, renewOpen, logoutConfirmOpen, renewPassword, formData, formTitles, resourceForm, resourceKinds, editingResource, passwordVisible, copyTarget, activeForm, actionTitle, actionNote, actionOpen, archiveConfirmOpen, environments, closeForm, currentEnvironment, submitForm, closeAction, submitAction, submitRenew, deferRenew, confirmLogout, archiveProject } = injectApp()
</script>

<template>
  <div v-if="activeForm" class="dialog" data-test="form-dialog">
    <h3>{{ activeForm === 'resource' ? `${editingResource ? '编辑资源' : '新建资源'} · ${formData.environment || currentEnvironment()?.name || '未创建环境'}` : activeForm === 'tab' ? `新建连接 · ${formData.kind}` : formTitles[activeForm] }}</h3>
    <input v-if="activeForm !== 'resource'" v-model="formData.name" data-test="form-name" :placeholder="activeForm === 'bin' ? 'bin 路径' : '名称'" />
    <template v-if="activeForm === 'resource'">
      <select v-model="formData.environment" data-test="resource-environment" :disabled="editingResource !== null">
        <option value="">自动选择环境（当前：{{ currentEnvironment()?.name ?? '未创建' }}）</option>
        <option v-for="environment in environments" :key="environment.name" :value="environment.name">{{ environment.name }}</option>
      </select>
      <input v-model="resourceForm.name" data-test="resource-name" placeholder="资源名称" />
      <select v-model="resourceForm.fd_kind" data-test="resource-kind"><option v-for="kind in resourceKinds" :key="kind" :value="kind">{{ kind }}</option></select>
      <input v-model="resourceForm.address" data-test="resource-address" placeholder="地址（host:port / URL / 路径）" />
      <input v-model="resourceForm.fd_username" data-test="resource-username" placeholder="用户名（可选）" />
      <input v-model="resourceForm.fd_credential_ref" data-test="resource-credential" placeholder="凭据引用，如 ssh-main / env:MYSQL_PASSWORD" />
      <p class="hint">凭据只保存引用；明文密码留在节点侧，不进入 Hub，也不进入 Agent 上下文。</p>
      <label class="check-row"><input v-model="resourceForm.mcp" type="checkbox" data-test="resource-mcp" />作为 MCP 暴露给 Agent</label>
      <label class="check-row"><input v-model="resourceForm.fd_sensitive" type="checkbox" data-test="resource-sensitive" />敏感资源，需任务授权</label>
      <input v-model="resourceForm.fd_task_grants" data-test="resource-grants" placeholder="授权任务 ID，逗号分隔" />
      <select v-model="resourceForm.mode" data-test="resource-mode"><option>只读</option><option>可写</option></select>
    </template>
    <select v-if="activeForm === 'project' || activeForm === 'session' || activeForm === 'tab'" v-model="formData.environment" data-test="form-environment"><option value="">{{ activeForm === 'project' ? `默认：${currentEnvironment()?.name ?? '未创建环境'}` : '自动选择环境' }}</option><option v-for="environment in environments" :key="environment.name" :value="environment.name">{{ environment.name }}</option></select>
    <select v-if="activeForm === 'tab'" v-model="formData.kind" data-test="form-kind"><option>Agent</option><option>SSH</option><option>SQL</option><option>Redis</option><option>Files</option><option>S3</option></select>
    <select v-if="activeForm === 'session' || (activeForm === 'tab' && formData.kind === 'Agent')" v-model="formData.agent" data-test="form-agent"><option>自动选择</option><option>opencode</option><option>goose</option><option>dsh</option></select>
    <button data-test="form-cancel" @click="closeForm">取消</button><button class="primary" data-test="form-submit" @click="submitForm">{{ activeForm === 'environment' || activeForm === 'resource' ? '保存' : '创建' }}</button>
  </div>
  <div v-if="actionOpen" class="dialog" data-test="action-dialog"><h3>{{ actionTitle }}</h3><p>{{ actionNote }}</p><input v-if="actionTitle === '复制当前环境'" v-model="copyTarget" data-test="copy-name" placeholder="新环境名称" /><input v-if="actionTitle === '从其他环境复制配置'" v-model="copyTarget" data-test="copy-source" placeholder="源环境" /><button data-test="action-cancel" @click="closeAction()">取消</button><button class="primary" data-test="action-submit" @click="submitAction">确定</button></div>
  <div v-if="archiveConfirmOpen" class="dialog" data-test="archive-confirm"><h3>归档项目</h3><p>归档后项目不再出现在默认列表，历史任务和审计仍保留。</p><button @click="archiveConfirmOpen = false">取消</button><button class="danger" data-test="archive-submit" @click="archiveProject">确认归档</button></div>
  <div v-if="shortcutsOpen" class="dialog" data-test="shortcuts-dialog"><h3>快捷键</h3><p>常用导航、新建与资源打开操作都可由键盘完成；危险操作仍需二次确认。</p><table class="tbl"><thead><tr><th>按键</th><th>动作</th><th>说明</th></tr></thead><tbody><tr v-for="item in shortcutKeys" :key="item.keys"><td class="mono">{{ item.keys }}</td><td>{{ item.action }}</td><td>{{ item.note }}</td></tr></tbody></table><p class="hint">退出不可由快捷键触发，只能从底部「更多」→「退出」并确认。</p><div class="dialog-actions"><span class="sp"></span><button class="primary" data-test="shortcuts-close" @click="shortcutsOpen = false">关闭</button></div></div>
  <div v-if="renewOpen" class="dialog" data-test="renew-dialog"><h3>登录已过期</h3><p>Web 会话已过期。输入管理密码继续当前工作；取消会回到登录页。</p><label>管理密码</label><div class="field-with-toggle"><input v-model="renewPassword" :type="passwordVisible.renew ? 'text' : 'password'" data-test="renew-password" placeholder="密码" autocomplete="current-password" /><button type="button" class="eye" :aria-label="passwordVisible.renew ? '隐藏密码' : '显示密码'" data-test="renew-password-toggle" @click="passwordVisible.renew = !passwordVisible.renew">{{ passwordVisible.renew ? '隐藏' : '显示' }}</button></div><div class="auth-actions"><button data-test="renew-later" @click="deferRenew">稍后</button><button class="primary" data-test="renew-submit" @click="submitRenew">续期</button></div></div>
  <div v-if="logoutConfirmOpen" class="dialog" data-test="logout-confirm"><p>退出后会回到登录页</p><button data-test="logout-submit" @click="confirmLogout">确认退出</button></div>
</template>
