<script setup lang="ts">
import { injectApp } from '../app-context'
import { paneKind } from '../model'

const { message, sqlEditor, activeSavedQuery, savedQueries, loadSavedQuery, saveSqlDraft, expandedPanes, toggleContext, paneMenu, paneMenuAnchor, panes, openForm, runReadOnlySql, sendSshKey, cancelLongPress, openPaneMenu, openActivePaneMenu, openPaneMenuLongPress, closePaneMenu, closePaneTab, closePaneTabsRight, closePaneTabsOthers, copyPaneTabTitle, addPane, closePane } = injectApp()
</script>

<template>
  <div class="page-head" data-test="view-workspace"><h2>工作区</h2><span>默认单 pane；按需分栏；会话上下文在顶部展开收起；消息区为单列事件流</span><span class="sp"></span><button data-test="new-session" @click="openForm('session')">＋ 新 Agent 会话</button><button data-test="new-pane" @click="addPane">＋ 新分栏</button></div>
  <div class="ws-panes" :class="panes.length > 1 ? 'multi' : 'single'">
    <article v-for="pane in panes" :key="pane.id" class="pane">
      <div class="pane-tabs">
        <button v-for="(tab, index) in pane.tabs" :key="tab.id" :class="{ active: index === pane.active }" data-test="pane-tab" @click="pane.active = index" @contextmenu.prevent="openPaneMenu(pane.id, index, $event)" @touchstart.passive="openPaneMenuLongPress(pane.id, index, $event)" @touchend.passive="cancelLongPress" @touchmove.passive="cancelLongPress">{{ tab.title }}</button>
        <button data-test="pane-tab-menu" @click="openActivePaneMenu(pane, $event)" @contextmenu.prevent="openActivePaneMenu(pane, $event)">⋯</button>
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
      <template v-for="tab in [pane.tabs[pane.active]]" :key="`content-${pane.id}-${tab?.id ?? 'empty'}`">
        <template v-if="tab">
          <template v-if="paneKind(tab.kind) === 'sql'">
            <div class="sql-wrap" data-test="sql-pane">
              <div class="sql-bar"><span class="dot run"></span><b>{{ tab.title }} · 已保存查询</b><span class="sp"></span><span class="chip">只读保护：仅 SELECT / SHOW / EXPLAIN</span><button data-test="sql-run" @click="message = runReadOnlySql(sqlEditor)">只读运行</button><button data-test="sql-save" @click="message = saveSqlDraft()">保存</button></div>
              <div class="sql-body">
                <div class="sql-list">
                  <button v-for="(text, query) in savedQueries" :key="query" class="sql-query" :class="{ on: activeSavedQuery === query }" data-test="sql-saved-query" @click="loadSavedQuery(query)">{{ query }}</button>
                </div>
                <div class="sql-main">
                  <textarea v-model="sqlEditor" class="sql-editor" data-test="sql-editor" spellcheck="false"></textarea>
                  <table class="tbl sql-table"><thead><tr><th>id</th><th>title</th><th>status</th></tr></thead><tbody><tr><td colspan="3">运行只读查询后在此显示结果</td></tr></tbody></table>
                </div>
              </div>
            </div>
          </template>
          <template v-else-if="paneKind(tab.kind) === 'terminal'">
            <div class="term" data-test="ssh-pane">
              <div><span class="p">{{ tab.title }}$</span> <span class="cursor"></span></div>
              <div class="dim">— {{ tab.context }} · {{ tab.node }} —</div>
            </div>
            <div class="term-keys" data-test="ssh-key-bar">
              <button v-for="key in ['↑','↓','←','→','Tab','Esc']" :key="key" data-test="ssh-key" @click="sendSshKey(key)">{{ key }}</button>
            </div>
          </template>
          <template v-else>
            <div class="agent-context">
              <span class="dot run"></span><b>{{ tab.title }}</b><span>agent: {{ tab.agent }}</span><span>node: {{ tab.node }}</span><span class="sp"></span>
              <button data-test="toggle-context" @click="toggleContext(pane.id)">{{ expandedPanes.has(pane.id) ? '收起上下文' : '展开上下文' }}</button>
              <div v-if="expandedPanes.has(pane.id)" class="agent-context-details">会话 {{ tab.title }} · {{ tab.context }} · 节点 {{ tab.node }}</div>
            </div>
            <div class="events">
              <div class="event"><span class="who">warn</span><span>权限确认必须在节点本机完成，Hub 不中转确认结果。</span></div>
              <div class="event"><span class="who">info</span><span>暂无会话消息；接入节点后由 node 转发 ACP 事件。</span></div>
            </div>
            <div class="chat-input">
              <div><button data-test="chat-at">@ 引用</button><button data-test="chat-file">文件</button><button data-test="chat-command">/ 命令</button></div>
              <textarea placeholder="@ 引用上下文，/ 输入命令；Shift+Enter 换行"></textarea>
              <div><span>Enter 发送 · Shift+Enter 换行</span><span class="sp"></span><span>agent: {{ tab.agent }}</span></div>
            </div>
          </template>
        </template>
        <div v-else class="pane-empty" data-test="pane-empty">
          <p>还没有打开的会话</p>
          <button @click="openForm('session')">新建 Agent 会话</button>
          <button @click="openForm('tab')">新建连接</button>
        </div>
      </template>
      <div class="pane-foot" data-test="pane-foot"><span>{{ pane.tabs[pane.active]?.kind ?? '—' }}</span><span>本机确认权限</span><span class="sp"></span><span>{{ pane.tabs[pane.active]?.title ?? '无活动标签' }}</span></div>
    </article>
  </div>
</template>
