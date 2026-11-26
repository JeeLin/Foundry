import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'
import { devProxy } from './dev-proxy.config'

export default defineConfig({
  plugins: [vue()],
  server: {
    host: '127.0.0.1',
    port: 3002,
    strictPort: true,
    proxy: devProxy,
  },
  build: {
    outDir: 'dist',
  },
})
