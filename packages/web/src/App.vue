<script lang="ts">
import { defineComponent } from 'vue'
import { useAppState } from './app'
import AuthScenes from './components/AuthScenes.vue'
import RailNav from './components/RailNav.vue'
import CommandOverlay from './components/CommandOverlay.vue'
import AppDialogs from './components/AppDialogs.vue'
import RailMenuToast from './components/RailMenuToast.vue'
import ChatView from './views/ChatView.vue'
import ConversationView from './views/ConversationView.vue'
import InboxView from './views/InboxView.vue'
import EnvironmentsView from './views/EnvironmentsView.vue'
import ResourcesView from './views/ResourcesView.vue'
import WorkbenchView from './views/WorkbenchView.vue'
import NodesView from './views/NodesView.vue'
import ProvidersView from './views/ProvidersView.vue'
import SkillsView from './views/SkillsView.vue'
import SettingsView from './views/SettingsView.vue'
import AuditView from './views/AuditView.vue'
import SessionsView from './views/SessionsView.vue'
import ProjectsView from './views/ProjectsView.vue'
import ProjectView from './views/ProjectView.vue'
import GitPlatformsView from './views/GitPlatformsView.vue'

export default defineComponent({
  name: 'App',
  components: { AuthScenes, RailNav, CommandOverlay, AppDialogs, RailMenuToast, ChatView, ConversationView, InboxView, ProjectsView, ProjectView, GitPlatformsView, EnvironmentsView, ResourcesView, WorkbenchView, NodesView, ProvidersView, SkillsView, SettingsView, AuditView, SessionsView },
  setup: useAppState,
})
</script>

<template>
  <div class="app-root" :class="{ 'has-dock': view === 'conversation' && dockOpen }">
    <AuthScenes v-if="scene !== 'app'" />
    <main v-else class="app-shell" data-scene="app" :class="{ 'rail-open': railOpen }">
      <button type="button" class="rail-toggle" data-test="rail-toggle" title="打开导航" @click="railOpen = !railOpen">☰</button>
      <div v-if="railOpen" class="rail-mask" data-test="rail-mask" @click="railOpen = false"></div>
      <RailNav />
      <section class="main">
        <div v-if="guideActive" class="guide-banner" data-test="guide-banner">
          <span>配置指南进行中 · 第 {{ guideStep + 1 }} / 5 步</span>
          <button type="button" class="btn btn-sm" data-test="guide-return" @click="reopenGuide">返回配置指南</button>
        </div>
        <header class="topbar" data-test="topbar">
          <nav class="topbar-nav" aria-label="对象">
            <button v-for="item in objectNav" :key="item.scene" type="button" class="topbar-item" :class="{ 'is-active': view === item.scene }" :data-scene="item.scene" :data-test="`rail-${item.scene}`" @click="show(item.scene)"><span class="ico">{{ item.ico }}</span>{{ item.label }}</button>
          </nav>
          <span class="sp"></span>
          <button type="button" class="topbar-item topbar-inbox-mobile" data-test="topbar-inbox" @click="show('inbox')">收件箱<span v-if="inboxCount" class="badge">{{ inboxCount }}</span></button>
          <button type="button" class="rail-search topbar-search" data-test="open-command-rail" @click="openCommand()"><span class="ico">⌕</span><span class="topbar-search-text">搜索会话 / 项目 / 节点</span><kbd>⌘K</kbd></button>
          <button type="button" class="topbar-item" :class="{ 'is-active': view === 'audit' }" data-scene="audit" data-test="rail-audit" @click="show('audit')">审计日志</button>
          <button type="button" class="topbar-item" data-test="topbar-shortcuts" @click="shortcutsOpen = true">快捷键</button>
          <button type="button" class="topbar-item" :class="{ 'is-active': view === 'settings' }" data-scene="settings" data-test="rail-settings" @click="show('settings')">设置</button>
        </header>
        <ChatView v-if="view === 'chat'" />
        <ConversationView v-else-if="view === 'conversation'" />
        <InboxView v-else-if="view === 'inbox'" />
        <ProjectsView v-else-if="view === 'projects'" />
        <ProjectView v-else-if="view === 'project'" />
        <GitPlatformsView v-else-if="view === 'git-platforms'" />
        <EnvironmentsView v-else-if="view === 'environments'" />
        <ResourcesView v-else-if="view === 'resources'" />
        <WorkbenchView v-else-if="view === 'workbench'" />
        <NodesView v-else-if="view === 'nodes'" />
        <ProvidersView v-else-if="view === 'providers'" />
        <SkillsView v-else-if="view === 'skills'" />
        <SettingsView v-else-if="view === 'settings'" />
        <SessionsView v-else-if="view === 'sessions'" />
        <AuditView v-else />
      </section>
      <CommandOverlay />
      <AppDialogs />
    </main>
    <RailMenuToast />
  </div>
</template>
