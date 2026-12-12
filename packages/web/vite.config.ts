import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'
import { devProxy } from './dev-proxy.config'
import { buildThemeBootScript } from './src/theme-boot'

/** F41: the first-frame boot script in index.html is generated from
 *  theme-contract.json at build/serve time, so the storage key, theme
 *  whitelist and browser-chrome colours exist in exactly one place. */
function themeBootPlugin() {
  return {
    name: 'fd-theme-boot',
    transformIndexHtml: () => [{ tag: 'script', children: buildThemeBootScript(), injectTo: 'head' as const }],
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
