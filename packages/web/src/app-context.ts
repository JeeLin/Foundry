import { inject } from 'vue'
import { appContextKey } from './app-key'
import type { useAppState } from './app'

export type AppContext = ReturnType<typeof useAppState>

export function injectApp(): AppContext {
  const context = inject(appContextKey) as AppContext | undefined
  if (!context) throw new Error('Foundry app context is not available')
  return context
}
