<script setup lang="ts">
import { injectApp } from '../app-context'

const { runtimeNodes, environments, tokens, scanRegistry, addBin, issueToken, revokeTokenAction, copyAdmission, show } = injectApp()
import { ref } from 'vue'
const binText = ref('')
const tokenEnv = ref('')

function addBinNow() {
  void addBin(binText.value).then(() => { binText.value = '' })
}
</script>

<template>
  <div class="view-inner" data-test="view-nodes">
    <div class="page-head"><h1>节点</h1><span class="sub">节点主动外联接入；绑定一个环境；报告可跑的 Agent 与标签</span><span class="sp"></span><button type="button" class="btn btn-sm" data-test="nodes-scan" @click="scanRegistry">重新扫描</button><button type="button" class="btn btn-sm" @click="show('environments')">环境页</button></div>
    <div class="pad">
      <div class="panel">
        <table class="tbl">
          <thead><tr><th>节点</th><th>状态</th><th>环境</th><th>标签</th><th>Agent（可用性）</th><th>当前执行</th><th>指纹</th></tr></thead><tbody>
            <tr v-for="node in runtimeNodes" :key="node.name" data-test="node-row"><td>{{ node.name }}</td><td>{{ node.status }}</td><td>{{ node.environment }}</td><td>{{ node.tags.join(' · ') || '—' }}</td><td>{{ node.agents.map((a) => `${a.name}（${a.status}）`).join('、') || '—' }}</td><td>{{ node.current || '空闲' }}</td><td class="mono">{{ node.fingerprint }}</td></tr>
            <tr v-if="!runtimeNodes.length"><td colspan="7">暂无接入节点；在下方生成准入令牌后启动 fdnode</td></tr>
          </tbody>
        </table>
      </div>
      <div class="panel">
        <h2>手填 bin</h2>
        <p class="desc">2s initialize 握手判三态：没找到 / 起不来 / 能用。不代装、不查安装环境。</p>
        <div class="sel-row"><input v-model="binText" class="inline-input" data-test="bin-input" placeholder="agent 可执行文件路径或命令名" /><button type="button" class="btn btn-sm" data-test="bin-add" @click="addBinNow">添加并扫描</button></div>
      </div>
      <div class="panel">
        <h2>准入令牌</h2>
        <p class="desc">准入令牌绑环境；节点接入后密钥对 + 指纹识别，与 Web 密码互不签发。</p>
        <div class="sel-row">
          <select v-model="tokenEnv" class="inline-input" data-test="token-env-select">
            <option value="">选择环境</option>
            <option v-for="env in environments" :key="env.name" :value="env.name">{{ env.name }}</option>
          </select>
          <button type="button" class="btn btn-sm" data-test="token-create" :disabled="!tokenEnv" @click="issueToken(tokenEnv)">生成令牌</button>
        </div>
        <table class="tbl tbl-top">
          <thead><tr><th>令牌</th><th>环境</th><th>状态</th><th></th></tr></thead><tbody>
            <tr v-for="t in tokens" :key="t.id"><td class="mono">{{ t.revoked ? '••••（已撤销）' : t.token }}</td><td>{{ t.environment }}</td><td>{{ t.revoked ? '已撤销' : t.used ? '已使用' : '有效' }}</td><td><button v-if="!t.revoked" type="button" class="btn btn-sm" data-test="token-revoke" @click="revokeTokenAction(t.id)">撤销</button> <button type="button" class="btn btn-sm" data-test="token-copy" @click="copyAdmission(t)">复制接入命令</button></td></tr>
            <tr v-if="!tokens.length"><td colspan="4">暂无准入令牌</td></tr>
          </tbody>
        </table>
        <p class="hint">命令形如：fdnode --hub https://hub.local:8080 --token fd_ad_…</p>
      </div>
    </div>
  </div>
</template>
