import type { InjectionKey } from 'vue'

// The injection key lives in its own module so the root state (app.ts) and the
// typed consumer helper (app-context.ts) share it without importing each other.
export const appContextKey: InjectionKey<unknown> = Symbol('foundry-app')
