import { defineConfig } from 'vite'
import type { Plugin } from 'vite'
import vue from '@vitejs/plugin-vue'
import { devProxy } from './dev-proxy.config'
import { buildThemeBootScript } from './src/theme-boot'

export const THEME_BOOT_FILE = 'theme-boot.js'
export const THEME_BOOT_URL = `/${THEME_BOOT_FILE}`

/** F41/FD-18: the first-frame boot script is generated from
 *  theme-contract.json at build/serve time, so the storage key, theme
 *  whitelist and browser-chrome colours exist in exactly one place.
 *  It ships as the external classic script `theme-boot.js` (no
 *  async/defer/module, injected at the head) instead of an inline
 *  <script>: the Hub CSP is `script-src 'self'` with no
 *  'unsafe-inline', which would block an inline boot script, while a
 *  same-origin external classic script stays blocking and keeps the
 *  no-flash-of-wrong-theme behaviour. In dev the same URL is served
 *  by middleware so `vite dev` runs the identical boot path. */
export function themeBootPlugin(): Plugin {
  return {
    name: 'fd-theme-boot',
    transformIndexHtml: () => [{
      tag: 'script',
      attrs: { src: THEME_BOOT_URL },
      injectTo: 'head-prepend',
    }],
    generateBundle() {
      this.emitFile({
        type: 'asset',
        fileName: THEME_BOOT_FILE,
        source: `${buildThemeBootScript()}\n`,
      })
    },
    configureServer(server) {
      server.middlewares.use((req, res, next) => {
        if (req.url !== THEME_BOOT_URL) {
          next()
          return
        }
        res.setHeader('Content-Type', 'text/javascript; charset=utf-8')
        res.end(`${buildThemeBootScript()}\n`)
      })
    },
  }
}

export default defineConfig({
  plugins: [vue(), themeBootPlugin()],
  server: {
    host: '0.0.0.0',
    port: 3002,
    strictPort: true,
    proxy: devProxy,
  },
  build: {
    outDir: 'dist',
  },
})
