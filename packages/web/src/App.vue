<script lang="ts">
import { defineComponent } from 'vue'
import { useAppState } from './app'
import AuthScenes from './components/AuthScenes.vue'
import RailNav from './components/RailNav.vue'
import CommandOverlay from './components/CommandOverlay.vue'
import AppDialogs from './components/AppDialogs.vue'
import RailMenuToast from './components/RailMenuToast.vue'
import WorkspaceView from './views/WorkspaceView.vue'
import SessionsView from './views/SessionsView.vue'
import ProjectsView from './views/ProjectsView.vue'
import TaskView from './views/TaskView.vue'
import EnvironmentsView from './views/EnvironmentsView.vue'
import RegistryView from './views/RegistryView.vue'
import NotificationsView from './views/NotificationsView.vue'
import AuditView from './views/AuditView.vue'
import SettingsView from './views/SettingsView.vue'

export default defineComponent({
  name: 'App',
  components: { AuthScenes, RailNav, CommandOverlay, AppDialogs, RailMenuToast, WorkspaceView, SessionsView, ProjectsView, TaskView, EnvironmentsView, RegistryView, NotificationsView, AuditView, SettingsView },
  setup: useAppState,
})
</script>

<template>
  <AuthScenes v-if="scene !== 'app'" />
  <main v-else class="app-shell" data-scene="app">
    <RailNav />
    <section class="content" :data-test="`view-${view}`">
      <WorkspaceView v-if="view === 'workspace'" />
      <SessionsView v-else-if="view === 'sessions'" />
      <ProjectsView v-else-if="view === 'projects'" />
      <EnvironmentsView v-else-if="view === 'environments'" />
      <RegistryView v-else-if="view === 'registry'" />
      <NotificationsView v-else-if="view === 'notifications'" />
      <AuditView v-else-if="view === 'audit'" />
      <SettingsView v-else-if="view === 'settings'" />
    </section>
    <TaskView />
    <CommandOverlay />
    <AppDialogs />
    <RailMenuToast />
  </main>
</template>
