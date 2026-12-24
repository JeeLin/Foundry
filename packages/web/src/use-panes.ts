import { computed, onUnmounted, reactive, ref, type Ref } from 'vue'
import type { RuntimeSession } from './api'
import type { ViewName } from './model'
import { copyText } from './clipboard'

export type AgentSession = { id: string; title: string; context: string; agent: string; updatedAt: number; node: string; kind?: string }
export type Pane = { id: number; tabs: AgentSession[]; active: number }
export type PaneMenu = { paneId: number; tabIndex: number }
export type SessionMenu = { session: AgentSession; index: number }
export type MenuAction = { key: string; label: string }

const LONG_PRESS_MS = 420
const MENU_SIZE = 240

type ShowView = (view: ViewName) => void
type ResumeSession = (id: string, node: string, agent: string, title: string) => void

export interface PanesDeps {
  runtimeLoaded: Ref<boolean>
  runtimeSessions: Ref<RuntimeSession[]>
  /// Resumes a runtime session; the app state owns the API call and its
  /// failure message.
  resumeSession: ResumeSession
  message: Ref<string>
  showError: (text: string) => void
  show: ShowView
  clearRailMenu: () => void
}

/// Workspace panes, their tabs, and the pane and session context menus.
export function usePanes(deps: PanesDeps) {
  // Each pane's context block expands on its own, not globally.
  const expandedPanes = reactive(new Set<number>())
  function toggleContext(paneId: number): void {
    if (!expandedPanes.delete(paneId)) expandedPanes.add(paneId)
  }

  const paneMenu = ref<PaneMenu | null>(null)
  const paneMenuAnchor = ref({ left: '0px', right: 'auto', top: '0px', bottom: 'auto' })
  const sessionMenu = ref<SessionMenu | null>(null)
  let longPressTimer: ReturnType<typeof setTimeout> | null = null

  const sessions = ref<AgentSession[]>([])
  let paneSeq = 1
  const panes = ref<Pane[]>([{ id: paneSeq, tabs: [], active: 0 }])
  const activePaneId = ref(paneSeq)

  const activePane = computed(() => panes.value.find((pane) => pane.id === activePaneId.value) ?? panes.value[0])

  /// A tab that only exists in this page (opened from a form) still needs a
  /// stable, unique id.
  function openSession(session: AgentSession, newPane = false): void {
    // Resuming an already-running ACP session would start it a second time on
    // the node; an open tab is just focused instead.
    // Sessions are identified by id: titles come from user input and two
    // sessions may share one.
    const alreadyOpen = panes.value.some((pane) => pane.tabs.some((tab) => tab.id === session.id))
    if (!newPane) {
      const existing = panes.value.find((pane) => pane.tabs.some((tab) => tab.id === session.id))
      if (existing) {
        activePaneId.value = existing.id
        existing.active = existing.tabs.findIndex((tab) => tab.id === session.id)
        deps.show('workspace')
        return
      }
    }
    if (!alreadyOpen && deps.runtimeLoaded.value) {
      const matched = deps.runtimeSessions.value.find((item) => item.id === session.id)
      if (matched) deps.resumeSession(matched.id, session.node, session.agent, session.title)
    }
    if (newPane) addPane()
    const pane = activePane.value
    const index = pane.tabs.findIndex((tab) => tab.id === session.id)
    if (index >= 0) pane.active = index
    else {
      pane.tabs.push({ ...session })
      pane.active = pane.tabs.length - 1
    }
    deps.show('workspace')
  }

  function openSessionMenu(session: AgentSession, index: number): void {
    sessionMenu.value = { session, index }
    paneMenu.value = null
  }

  function closeSessionMenu(): void {
    sessionMenu.value = null
  }

  function sessionMenuItems(): MenuAction[] {
    return [
      { key: 'continue', label: '继续' },
      { key: 'new-pane', label: '新分栏打开' },
    ]
  }

  function runSessionMenuAction(key: string): void {
    const menu = sessionMenu.value
    if (!menu) return
    closeSessionMenu()
    if (key === 'continue') openSession(menu.session)
    else if (key === 'new-pane') openSession(menu.session, true)
  }

  function startLongPress(action: () => void): void {
    cancelLongPress()
    longPressTimer = setTimeout(() => {
      action()
      longPressTimer = null
    }, LONG_PRESS_MS)
  }

  function cancelLongPress(): void {
    if (!longPressTimer) return
    clearTimeout(longPressTimer)
    longPressTimer = null
  }

  function openSessionMenuLongPress(session: AgentSession, index: number): void {
    startLongPress(() => openSessionMenu(session, index))
  }

  function openPaneMenu(paneId: number, tabIndex: number, event: MouseEvent | Element): void {
    paneMenu.value = { paneId, tabIndex }
    sessionMenu.value = null
    deps.clearRailMenu()
    let x: number
    let y: number
    if (event instanceof MouseEvent) {
      x = event.clientX
      y = event.clientY
    } else {
      const rect = event.getBoundingClientRect()
      x = rect.left
      y = rect.bottom
    }
    const right = window.innerWidth - x
    const bottom = window.innerHeight - y
    paneMenuAnchor.value = { left: right < MENU_SIZE ? `auto` : `${x}px`, right: right < MENU_SIZE ? `${right}px` : `auto`, top: bottom < MENU_SIZE ? `auto` : `${y}px`, bottom: bottom < MENU_SIZE ? `${bottom}px` : `auto` }
  }

  function openActivePaneMenu(pane: Pane, event: MouseEvent | Element): void {
    openPaneMenu(pane.id, pane.active, event)
  }

  function openPaneMenuLongPress(paneId: number, tabIndex: number, event: Event): void {
    const target = event.currentTarget as Element
    startLongPress(() => openPaneMenu(paneId, tabIndex, target))
  }

  function closePaneMenu(): void {
    paneMenu.value = null
  }

  function closePaneTab(pane: Pane, index: number): void {
    if (pane.tabs.length <= 1) return
    pane.tabs.splice(index, 1)
    if (pane.active >= pane.tabs.length) pane.active = pane.tabs.length - 1
    closePaneMenu()
  }

  function closePaneTabsRight(pane: Pane, index: number): void {
    pane.tabs.splice(index + 1)
    if (pane.active > index) pane.active = index
    closePaneMenu()
  }

  function closePaneTabsOthers(pane: Pane, index: number): void {
    pane.tabs = [pane.tabs[index]]
    pane.active = 0
    closePaneMenu()
  }

  async function copyPaneTabTitle(paneId: number, index: number): Promise<void> {
    const pane = panes.value.find((item) => item.id === paneId)
    const title = pane?.tabs[index]?.title ?? ''
    closePaneMenu()
    if (!title) {
      deps.message.value = '没有可复制的标题'
      return
    }
    if (await copyText(title)) {
      deps.message.value = `已复制标题：${title}`
    } else {
      deps.showError('复制失败，请手动选择标题文本')
    }
  }

  /// Splits the workspace with an empty new pane: the user then picks a tab
  /// for it, rather than getting a copy of the tab that happened to be active.
  function addPane(): void {
    openInNewPane(undefined)
  }

  /// Opens a tab in its own pane on the right; the prototype's "new connection
  /// in this pane" uses the same split.
  function openInNewPane(tab: AgentSession | undefined): void {
    paneSeq += 1
    panes.value.push({ id: paneSeq, tabs: tab ? [{ ...tab }] : [], active: 0 })
    activePaneId.value = paneSeq
  }

  function focusPane(id: number): void {
    if (panes.value.some((pane) => pane.id === id)) activePaneId.value = id
  }

  function closePane(id: number): void {
    panes.value = panes.value.filter((pane) => pane.id !== id)
    if (activePaneId.value === id) activePaneId.value = panes.value[0]?.id ?? activePaneId.value
  }

  onUnmounted(() => {
    // A pending long-press timer would otherwise fire after the component is gone.
    if (longPressTimer) clearTimeout(longPressTimer)
    longPressTimer = null
  })

  return {
    expandedPanes,
    toggleContext,
    paneMenu,
    paneMenuAnchor,
    sessionMenu,
    sessions,
    panes,
    activePane,
    openSession,
    openSessionMenu,
    closeSessionMenu,
    sessionMenuItems,
    runSessionMenuAction,
    cancelLongPress,
    openSessionMenuLongPress,
    openPaneMenu,
    openActivePaneMenu,
    openPaneMenuLongPress,
    closePaneMenu,
    closePaneTab,
    closePaneTabsRight,
    closePaneTabsOthers,
    copyPaneTabTitle,
    addPane,
    focusPane,
    closePane,
  }
}
