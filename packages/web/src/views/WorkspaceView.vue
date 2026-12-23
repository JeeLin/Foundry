<script setup lang="ts">
import { injectApp } from '../app-context'

const { message, sqlEditor, activeSavedQuery, contextExpanded, paneMenu, paneMenuAnchor, panes, activeTab, openForm, runReadOnlySql, sendSshKey, startLongPress, cancelLongPress, openPaneMenu, closePaneMenu, closePaneTab, closePaneTabsRight, closePaneTabsOthers, copyPaneTabTitle, addPane, closePane } = injectApp()
</script>

<template>
  <div class="page-head" data-test="view-workspace"><h2>工作区</h2><span>默认单 pane；按需分栏；会话上下文在顶部展开收起；消息区为单列事件流</span><span class="sp"></span><button data-test="new-session" @click="openForm('session')">＋ 新 Agent 会话</button><button data-test="new-pane" @click="addPane">＋ 新分栏</button></div>
  <div class="ws-panes" :class="panes.length > 1 ? 'multi' : 'single'">
    <article v-for="pane in panes" :key="pane.id" class="pane">
      <div class="pane-tabs">
        <button v-for="(tab, index) in pane.tabs" :key="tab.title" :class="{ active: index === pane.active }" data-test="pane-tab" @click="pane.active = index" @contextmenu.prevent="openPaneMenu(pane.id, index, $event)" @touchstart.passive="startLongPress(() => openPaneMenu(pane.id, index))" @touchend.passive="cancelLongPress" @touchmove.passive="cancelLongPress">{{ tab.title }}</button>
        <button data-test="pane-tab-menu" @click="openPaneMenu(pane.id, pane.active, $event)" @contextmenu.prevent="openPaneMenu(pane.id, pane.active, $event)">⋯</button>
        <div v-if="paneMenu?.paneId === pane.id" class="ctx-menu on pane-tab-context" data-test="pane-tab-context-menu" :style="paneMenuAnchor">
          <button data-test="pane-menu-close-current" @click="closePaneTab(pane, paneMenu.tabIndex)">关闭当前</button>
          <button data-test="pane-menu-close-right" @click="closePaneTabsRight(pane, paneMenu.tabIndex)">关闭右侧</button>
          <button data-test="pane-menu-close-others" @click="closePaneTabsOthers(pane, paneMenu.tabIndex)">关闭其他</button>
          <button data-test="pane-menu-new-connection" @click="openForm('tab'); closePaneMenu()">新建连接</button>
          <button data-test="pane-menu-copy-title" @click="copyPaneTabTitle(pane.id, paneMenu.tabIndex)">复制标题</button>
        </div>
        <button data-test="new-connection" @click="openForm('tab')">＋</button>
        <span class="sp"></span>
        <button v-if="panes.length > 1" data-test="close-pane" @click="closePane(pane.id)">×</button>
      </div>
      <template v-if="activeTab">
        <template v-if="activeTab.kind === 'SQL'">
          <div class="sql-wrap" data-test="sql-pane">
            <div class="sql-bar"><span class="dot run"></span><b>{{ activeTab.title }} · 已保存查询</b><span class="sp"></span><span class="chip">只读保护：仅 SELECT / SHOW / EXPLAIN</span><button data-test="sql-run" @click="message = runReadOnlySql(sqlEditor)">只读运行</button><button data-test="sql-save" @click="message = '已保存到当前 SQL 资源'">保存</button></div>
            <div class="sql-body">
              <div class="sql-list">
                <button v-for="query in ['在线任务状态','最近失败任务','节点心跳']" :key="query" class="sql-query" :class="{ on: activeSavedQuery === query }" data-test="sql-saved-query" @click="activeSavedQuery = query">{{ query }}</button>
              </div>
              <div class="sql-main">
                <textarea v-model="sqlEditor" class="sql-editor" data-test="sql-editor" spellcheck="false"></textarea>
                <table class="tbl sql-table"><thead><tr><th>id</th><th>title</th><th>status</th></tr></thead><tbody><tr><td colspan="3">运行只读查询后在此显示结果</td></tr></tbody></table>
              </div>
            </div>
          </div>
        </template>
        <template v-else-if="activeTab.kind === 'SSH' || activeTab.kind === 'Redis' || activeTab.kind === 'Files' || activeTab.kind === 'S3'">
          <div class="term" data-test="ssh-pane">
            <div><span class="p">{{ activeTab.title }}$</span> <span class="cursor"></span></div>
            <div class="dim">— {{ activeTab.context }} · {{ activeTab.node }} —</div>
          </div>
          <div class="term-keys" data-test="ssh-key-bar">
            <button v-for="key in ['↑','↓','←','→','Tab','Esc']" :key="key" data-test="ssh-key" @click="sendSshKey(key)">{{ key }}</button>
          </div>
        </template>
        <template v-else>
          <div class="agent-context">
            <span class="dot run"></span><b>{{ activeTab.title }}</b><span>agent: {{ activeTab.agent }}</span><span>node: {{ activeTab.node }}</span><span class="sp"></span>
            <button data-test="toggle-context" @click="contextExpanded = !contextExpanded">{{ contextExpanded ? '收起上下文' : '展开上下文' }}</button>
            <div v-if="contextExpanded" class="agent-context-details">会话 {{ activeTab.title }} · {{ activeTab.context }} · 节点 {{ activeTab.node }}</div>
          </div>
          <div class="events">
            <div class="event"><span class="who">warn</span><span>权限确认必须在节点本机完成，Hub 不中转确认结果。</span></div>
            <div class="event"><span class="who">info</span><span>暂无会话消息；接入节点后由 node 转发 ACP 事件。</span></div>
          </div>
          <div class="chat-input">
            <div><button data-test="chat-at">@ 引用</button><button data-test="chat-file">文件</button><button data-test="chat-command">/ 命令</button></div>
            <textarea placeholder="@ 引用上下文，/ 输入命令；Shift+Enter 换行"></textarea>
            <div><span>Enter 发送 · Shift+Enter 换行</span><span class="sp"></span><span>agent: {{ activeTab.agent }}</span></div>
          </div>
        </template>
      </template>
      <div v-else class="pane-empty" data-test="pane-empty">
        <p>还没有打开的会话</p>
        <button @click="openForm('session')">新建 Agent 会话</button>
        <button @click="openForm('tab')">新建连接</button>
      </div>
    </article>
  </div>
</template>
