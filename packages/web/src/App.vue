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
import TagsView from './views/TagsView.vue'
import EnvironmentsView from './views/EnvironmentsView.vue'
import ResourcesView from './views/ResourcesView.vue'
import WorkbenchView from './views/WorkbenchView.vue'
import NodesView from './views/NodesView.vue'
import ProvidersView from './views/ProvidersView.vue'
import SkillsView from './views/SkillsView.vue'
import SettingsView from './views/SettingsView.vue'
import AuditView from './views/AuditView.vue'
import SessionsView from './views/SessionsView.vue'

export default defineComponent({
  name: 'App',
  components: { AuthScenes, RailNav, CommandOverlay, AppDialogs, RailMenuToast, ChatView, ConversationView, InboxView, TagsView, EnvironmentsView, ResourcesView, WorkbenchView, NodesView, ProvidersView, SkillsView, SettingsView, AuditView, SessionsView },
  setup: useAppState,
})
</script>

<template>
  <div class="app-root" :class="{ 'has-dock': view === 'conversation' && dockOpen }">
    <AuthScenes v-if="scene !== 'app'" />
    <main v-else class="app-shell" data-scene="app">
      <RailNav />
      <section class="main">
        <ChatView v-if="view === 'chat'" />
        <ConversationView v-else-if="view === 'conversation'" />
        <InboxView v-else-if="view === 'inbox'" />
        <TagsView v-else-if="view === 'tags'" />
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
