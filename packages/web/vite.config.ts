import { readFileSync } from 'node:fs'
import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'

const hub = JSON.parse(readFileSync(new URL('./dev-hub.config.json', import.meta.url), 'utf8'))

export default defineConfig({
  plugins: [vue()],
  server: {
    proxy: {
      '/api': `http://${hub.host}:${hub.port}`,
      '/health': `http://${hub.host}:${hub.port}`,
    },
  },
})
