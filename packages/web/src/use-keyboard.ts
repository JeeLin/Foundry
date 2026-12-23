import { onMounted, onUnmounted, type Ref } from 'vue'
import { CHORD_MS, DEFAULT_RESOURCE_KIND, routeForCommand, type ViewName } from './model'
import type { Environment, Resource } from './api'

/// A writable ref, as narrow as the keyboard handler needs it: menus only
/// ever get closed here, so the exact payload type does not matter.
type Clearable<T = unknown> = { value: T }

/// Everything Escape closes. The refs stay owned by the app state; this
/// module only reacts to keys.
export interface KeyboardOverlays {
  drawerOpen: Ref<boolean>
  railOpen: Ref<boolean>
  moreOpen: Ref<boolean>
  shortcutsOpen: Ref<boolean>
  renewOpen: Ref<boolean>
  logoutConfirmOpen: Ref<boolean>
  commandOpen: Ref<boolean>
  activeForm: Ref<string>
  actionOpen: Ref<boolean>
  taskActionOpen: Ref<boolean>
  archiveConfirmOpen: Ref<boolean>
  deleteConfirmOpen: Ref<boolean>
  paneMenu: Clearable<unknown>
  sessionMenu: Clearable<unknown>
  railMenu: Clearable<unknown>
}

type ShowView = (view: ViewName) => void
type OpenForm = (name: string) => void
type CurrentEnvironment = () => Environment | undefined
type OpenResourcePane = (resource: Resource, environment: string) => void

export interface KeyboardDeps {
  overlays: KeyboardOverlays
  /// Hides the renewal dialog and forgets its password.
  closeRenew: () => void
  show: ShowView
  openForm: OpenForm
  currentEnvironment: CurrentEnvironment
  openResourcePane: OpenResourcePane
  message: Ref<string>
}

/// The chord combos are typed key by key: the first key arms a short timer,
/// and the next key must complete the same combo.
const chordCombos = [
  { keys: ['g', 'w'], command: 'g w' },
  { keys: ['g', 's'], command: 'g s' },
  { keys: ['g', 'p'], command: 'g p' },
  { keys: ['g', 'e'], command: 'g e' },
  { keys: ['g', 'n'], command: 'g n' },
  { keys: ['n', 'p'], command: 'n p' },
  { keys: ['n', 'e'], command: 'n e' },
  { keys: ['n', 'r'], command: 'n r' },
  { keys: ['r', 's', 's', 'h'], command: 'r ssh' },
  { keys: ['r', 's', 'q', 'l'], command: 'r sql' },
]

/// Global keyboard handling: Escape closes overlays, `?` opens shortcuts,
/// Ctrl/Cmd+K opens commands, and bare letters feed the chord combos.
export function useKeyboard(deps: KeyboardDeps): void {
  const { overlays } = deps
  let chordKeys: string[] = []
  let chordTimer: ReturnType<typeof setTimeout> | null = null

  function resetChord(): void {
    chordKeys = []
    if (chordTimer) clearTimeout(chordTimer)
    chordTimer = null
  }

  function handleChord(key: string): boolean {
    const keys = [...chordKeys, key]
    const match = chordCombos.find((combo) => combo.keys.length === keys.length && combo.keys.every((item, index) => item === keys[index]))
    if (match) {
      const combo = match.command
      resetChord()
      const target = routeForCommand(combo)
      if (target) {
        deps.show(target)
        return true
      }
      if (combo.startsWith('n ')) {
        deps.openForm(combo === 'n p' ? 'project' : combo === 'n e' ? 'environment' : 'resource')
        return true
      }
      const wanted = combo === 'r ssh' ? [DEFAULT_RESOURCE_KIND] : ['SQL', 'MySQL']
      const environment = deps.currentEnvironment()
      const resource = environment?.resources?.find((item) => wanted.includes(item.fd_kind || DEFAULT_RESOURCE_KIND))
      if (resource && environment) deps.openResourcePane(resource, environment.name)
      else deps.message.value = `当前环境没有 ${combo === 'r ssh' ? DEFAULT_RESOURCE_KIND : 'SQL'} 资源`
      return true
    }
    if (chordCombos.some((combo) => combo.keys.length > keys.length && keys.every((item, index) => combo.keys[index] === item))) {
      chordKeys = keys
      if (chordTimer) clearTimeout(chordTimer)
      chordTimer = setTimeout(resetChord, CHORD_MS)
      return true
    }
    resetChord()
    return false
  }

  function onGlobalKeydown(event: KeyboardEvent): void {
    if (event.key === 'Escape') {
      resetChord()
      overlays.drawerOpen.value = false
      overlays.railOpen.value = false
      overlays.moreOpen.value = false
      overlays.shortcutsOpen.value = false
      if (overlays.renewOpen.value) deps.closeRenew()
      overlays.logoutConfirmOpen.value = false
      overlays.commandOpen.value = false
      overlays.activeForm.value = ''
      overlays.actionOpen.value = false
      overlays.taskActionOpen.value = false
      overlays.archiveConfirmOpen.value = false
      overlays.deleteConfirmOpen.value = false
      overlays.paneMenu.value = null
      overlays.sessionMenu.value = null
      overlays.railMenu.value = null
      return
    }
    const target = event.target as HTMLElement | null
    const typing = target?.tagName === 'INPUT' || target?.tagName === 'TEXTAREA' || target?.tagName === 'SELECT'
    if (typing) {
      resetChord()
      return
    }
    if (event.metaKey || event.ctrlKey || event.altKey) {
      // A modifier starts no chord, and an armed prefix must not survive one:
      // g, Ctrl+K would otherwise still complete the g p chord on the next p.
      resetChord()
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k') {
        overlays.commandOpen.value = true
      }
      return
    }
    if (event.key === '?') {
      overlays.shortcutsOpen.value = true
      return
    }
    if (event.key.length === 1) handleChord(event.key.toLowerCase())
  }

  onMounted(() => window.addEventListener('keydown', onGlobalKeydown))
  onUnmounted(() => {
    window.removeEventListener('keydown', onGlobalKeydown)
    // A pending chord timer would otherwise fire after the component is gone.
    if (chordTimer) clearTimeout(chordTimer)
  })
}
