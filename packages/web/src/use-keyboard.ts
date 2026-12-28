import { onMounted, onUnmounted, type Ref } from 'vue'
import { CHORD_MS, type ViewName, routeForCommand } from './model'

export function useKeyboard(deps: {
  openSel: Ref<string | null>
  commandOpen: Ref<boolean>
  shortcutsOpen: Ref<boolean>
  renewOpen: Ref<boolean>
  commandText: Ref<string>
  show: (view: ViewName) => void
}): void {
  let chord = ''
  let chordTimer: ReturnType<typeof setTimeout> | undefined

  function clearChord(): void {
    chord = ''
    if (chordTimer !== undefined) clearTimeout(chordTimer)
    chordTimer = undefined
  }

  function onKeydown(event: KeyboardEvent): void {
    if (event.key === 'Escape') {
      deps.openSel.value = null
      deps.commandOpen.value = false
      deps.shortcutsOpen.value = false
      deps.renewOpen.value = false
      clearChord()
      return
    }
    if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k') {
      event.preventDefault()
      deps.commandOpen.value = !deps.commandOpen.value
      deps.commandText.value = ''
      return
    }
    const target = event.target as HTMLElement | null
    if (target && (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.tagName === 'SELECT')) {
      clearChord()
      return
    }
    if (event.metaKey || event.ctrlKey || event.altKey) return
    if (chord) {
      const combo = `${chord} ${event.key}`
      clearChord()
      const route = routeForCommand(combo)
      if (route) deps.show(route)
      return
    }
    if (event.key === '?') {
      event.preventDefault()
      deps.shortcutsOpen.value = true
      return
    }
    if (event.key.toLowerCase() === 'e') {
      deps.show('environments')
      return
    }
    if (event.key === 'g') {
      chord = 'g'
      chordTimer = setTimeout(clearChord, CHORD_MS)
    }
  }

  onMounted(() => window.addEventListener('keydown', onKeydown))
  onUnmounted(() => {
    window.removeEventListener('keydown', onKeydown)
    clearChord()
  })
}
