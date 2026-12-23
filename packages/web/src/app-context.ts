import { inject, type InjectionKey } from 'vue'
import type { useAppState } from './app'

export type AppContext = ReturnType<typeof useAppState>

export const appContextKey: InjectionKey<AppContext> = Symbol('foundry-app')

export function injectApp(): AppContext {
  const context = inject(appContextKey)
  if (!context) throw new Error('Foundry app context is not available')
  return context
}
