import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'

const port = Number(process.env.VITE_PORT ?? 3002)
const hubTarget = process.env.FDHUB_PROXY_TARGET ?? 'http://127.0.0.1:8080'

export default defineConfig({
  plugins: [vue()],
  server: {
    host: '0.0.0.0',
    port,
    proxy: {
      '/api': hubTarget,
      '/health': hubTarget,
    },
  },
})
