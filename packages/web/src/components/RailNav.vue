<script setup lang="ts">
import { injectApp } from '../app-context'
import { DEFAULT_RESOURCE_KIND, NODE_OFFLINE } from '../model'

const { view, railOpen, moreOpen, shortcutsOpen, logoutConfirmOpen, commandOpen, runtimeProjectStats, formatSessionClock, sessionMenu, sessionMenuItems, runSessionMenuAction, resourceIcon, environments, projects, sessions, noticeList, show, openForm, selectEnvironment, environmentOnline, openProject, openProjects, openSession, openSessionMenu, cancelLongPress, openSessionMenuLongPress, openRailMenu, openResourcePane } = injectApp()
</script>

<template>
  <aside class="rail" :class="{ open: railOpen }" data-test="rail" @contextmenu.self.prevent="openRailMenu('blank', '左侧栏', $event)">
    <button class="brand" data-test="rail-brand" @click="show('workspace')"><span class="mark">F</span> FOUNDRY</button>
    <button class="rail-search" data-test="open-command-rail" @click="commandOpen = true"><span class="ico">⌕</span><span>搜索 / 命令</span><kbd>⌘K</kbd></button>
    <nav>
      <section class="nav-group">
        <div class="nav-item" :class="{ 'is-active': view === 'environments' }" data-test="rail-environment-root" data-menu="environment-root" @contextmenu.prevent="openRailMenu('environment-root', '环境', $event)"><span class="ico">E</span><span class="t"><button data-test="rail-environments" @click="show('environments')">环境</button></span><span class="badge">{{ environments.length }}</span><button class="nav-add" data-test="add-environment" @click="openForm('environment')">＋</button></div>
        <div class="nav-children">
          <template v-for="env in environments" :key="env.name">
            <button class="nav-child" data-test="rail-environment" data-menu="environment" @click="selectEnvironment(env.name)" @contextmenu.prevent="openRailMenu('environment', env.name, $event, { environment: env.name })"><span class="t"><span class="dot" :class="environmentOnline(env) ? 'on' : 'off'"></span>{{ env.name }}</span><span class="d">{{ environmentOnline(env) ? `${env.resources?.length ?? 0} 资源` : NODE_OFFLINE }}</span></button>
            <div v-if="env.resources?.length" class="nav-subchildren">
              <div v-for="resource in env.resources" :key="`${env.name}-${resource.id}`" class="nav-res-item" data-test="rail-resource" data-menu="resource" @click="openResourcePane(resource, env.name)" @contextmenu.prevent="openRailMenu('resource', resource.name, $event, { environment: env.name, resource })"><span class="ic">{{ resourceIcon(resource) }}</span><span class="t">{{ resource.name }}</span><span class="kind">{{ resource.fd_kind || DEFAULT_RESOURCE_KIND }}</span></div>
            </div>
          </template>
        </div>
      </section>
      <section class="nav-group">
        <div class="nav-item" :class="{ 'is-active': view === 'projects' }" data-test="rail-project-root" data-menu="project-root" @contextmenu.prevent="openRailMenu('project-root', '项目', $event)"><span class="ico">P</span><span class="t"><button data-test="rail-projects" @click="openProjects()">项目</button></span><span class="badge">{{ runtimeProjectStats.running }} 在跑</span><button class="nav-add" data-test="add-project" @click="openForm('project')">＋</button></div>
        <div class="nav-children">
          <button v-for="project in projects" :key="project.name" class="nav-child" data-test="rail-project" data-menu="project" @click="openProject(project.name)" @contextmenu.prevent="openRailMenu('project', project.name, $event, { project })"><span class="t">{{ project.name }}</span><span class="d">{{ project.environment || '未绑定环境' }}</span></button>
        </div>
      </section>
      <section class="nav-group session-group">
        <div class="nav-item" :class="{ 'is-active': view === 'sessions' || view === 'workspace' }" data-test="rail-session-root" data-menu="session-root" @contextmenu.prevent="openRailMenu('session-root', '最近会话', $event)"><span class="ico">W</span><span class="t"><button data-test="rail-sessions" @click="show('sessions')">最近会话</button></span><span class="badge">{{ sessions.length }}</span><button class="nav-add" data-test="add-session" @click="openForm('session')">＋</button></div>
        <div class="nav-children session-list">
          <div v-for="(session, index) in sessions" :key="session.id" class="nav-child-wrap">
            <button class="nav-child" data-test="rail-session" @click="openSession(session)" @contextmenu.prevent="openSessionMenu(session, index)" @touchstart.passive="openSessionMenuLongPress(session, index)" @touchend.passive="cancelLongPress" @touchmove.passive="cancelLongPress"><span class="t">{{ session.title }}</span><span class="time">{{ session.updatedAt ? formatSessionClock(session.updatedAt) : '' }}</span></button>
            <button class="nav-menu-button" data-test="rail-session-menu" @click="openSessionMenu(session, index)" @contextmenu.prevent="openSessionMenu(session, index)">⋯</button>
            <div v-if="sessionMenu?.index === index" class="ctx-menu on" data-test="session-context-menu">
              <button v-for="item in sessionMenuItems()" :key="item.key" :data-test="`session-menu-${item.key}`" @click="runSessionMenuAction(item.key)">{{ item.label }}</button>
            </div>
          </div>
        </div>
      </section>
    </nav>
    <div class="rail-foot">
      <button data-test="rail-notifications" @click="show('notifications')"><span class="ico">N</span><span>通知</span><span class="badge">{{ noticeList.length }}</span></button>
      <span class="foot-sp"></span>
      <button class="foot-more-btn" data-test="rail-more" @click="moreOpen = !moreOpen"><span class="ico">⋯</span><span>更多</span></button>
      <div v-if="moreOpen" class="rail-pop on" role="menu">
        <button role="menuitem" data-test="more-audit" @click="show('audit')"><span class="ico">A</span><span>审计日志</span></button>
        <button role="menuitem" data-test="more-settings" @click="show('settings')"><span class="ico">G</span><span>设置</span></button>
        <button role="menuitem" data-test="more-shortcuts" @click="shortcutsOpen = true"><span class="ico">?</span><span>快捷键</span></button>
        <div class="ctx-sep"></div>
        <button role="menuitem" data-test="more-logout" @click="logoutConfirmOpen = true"><span class="ico">L</span><span>退出</span></button>
      </div>
    </div>
  </aside>
</template>
