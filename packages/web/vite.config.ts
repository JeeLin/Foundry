import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'

const port = Number(process.env.VITE_PORT ?? 8002)
const hubTarget = process.env.FDHUB_PROXY_TARGET ?? `http://127.0.0.1:${port}`

export default defineConfig({
  plugins: [vue()],
  server: {
    port,
    proxy: {
      '/api': hubTarget,
      '/health': hubTarget,
    },
  },
})
