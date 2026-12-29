import { fileURLToPath, URL } from 'node:url'
import tailwindcss from '@tailwindcss/vite'
import react from '@vitejs/plugin-react'
import { defineConfig } from 'vite'

const at = (path: string) => fileURLToPath(new URL(path, import.meta.url))

/* Settings › Chat › Skills and servers over an in-memory engine, built and
   served by `vite preview`: no engine or console proxies. */
export default defineConfig({
  root: at('../..'),
  plugins: [react(), tailwindcss()],
  resolve: {
    alias: [
      { find: /^@\/lib\/iii-client$/, replacement: at('./mock-iii.js') },
      { find: /^@\/lib\/backend$/, replacement: at('./backend.js') },
      { find: '@', replacement: at('../../src') },
    ],
  },
  build: {
    outDir: at('../../../../target/tool-switches-harness-dist'),
    emptyOutDir: true,
    rollupOptions: { input: at('./index.html') },
  },
  preview: { host: '127.0.0.1', port: 4182, strictPort: true },
})
