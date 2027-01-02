import { existsSync, readFileSync } from 'node:fs'
import { extname, join, resolve } from 'node:path'
import { fileURLToPath, URL } from 'node:url'
import tailwindcss from '@tailwindcss/vite'
import react from '@vitejs/plugin-react'
import type { Plugin } from 'vite'
import { configDefaults, defineConfig } from 'vitest/config'
import { directPageOrNoOrigin } from './dev-origin'
import { notice } from './notice'

// Engine WebSocket URL, same knob as the `ade` binary's `--url`
// (DEFAULT_ENGINE_URL in src/config.rs).
const ENGINE_URL = process.env.III_ENGINE_URL ?? 'ws://127.0.0.1:49134'

/**
 * Dev-only: serve a worker's injected UI from a local build instead of the
 * bundle the running worker embeds, so a UI change under `<worker>/ui` shows
 * in the console without rebuilding and restarting that worker.
 *
 *   III_WORKER_UI_OVERRIDES="harness=../../harness/ui/dist,voice=../../voice/ui/dist"
 *
 * Only `/ui/<scope>/<file>` requests for a listed scope are answered here;
 * everything else still proxies to the ADE worker, which keeps the
 * worker's `ade::ui::asset` observer (and the hash in `?v=`) its own.
 */
function workerUiOverrides(): Plugin {
  const spec = process.env.III_WORKER_UI_OVERRIDES ?? ''
  const dirs = new Map<string, string>()
  for (const entry of spec.split(',')) {
    const [scope, dir] = entry.split('=')
    if (scope?.trim() && dir?.trim()) {
      dirs.set(scope.trim(), resolve(process.cwd(), dir.trim()))
    }
  }
  const types: Record<string, string> = {
    '.js': 'text/javascript',
    '.mjs': 'text/javascript',
    '.css': 'text/css',
    '.map': 'application/json',
  }
  return {
    name: 'iii-worker-ui-overrides',
    apply: 'serve',
    configureServer(server) {
      if (dirs.size === 0) return
      for (const [scope, dir] of dirs) {
        server.config.logger.info(`[worker-ui] /ui/${scope}/* ← ${dir}`)
      }
      server.middlewares.use((req, res, next) => {
        const match = /^\/ui\/([^/?]+)\/([^?]+)/.exec(req.url ?? '')
        const dir = match && dirs.get(match[1])
        if (!dir) return next()
        const file = join(dir, match[2])
        if (!file.startsWith(dir) || !existsSync(file)) return next()
        res.setHeader(
          'Content-Type',
          types[extname(file)] ?? 'application/octet-stream',
        )
        res.setHeader('Cache-Control', 'no-store')
        res.end(readFileSync(file))
      })
    },
  }
}

export default defineConfig({
  // Relative asset paths so the embedded SPA works behind a reverse
  // proxy that mounts the console at an arbitrary subpath.
  base: './',
  plugins: [
    react({ compiler: true }),
    tailwindcss(),
    workerUiOverrides(),
    notice(),
  ],
  resolve: {
    alias: {
      '@': fileURLToPath(new URL('./src', import.meta.url)),
    },
    // The Traces package resolves its own node_modules; one React (and one
    // QueryClient context) for the whole page whatever versions it pins.
    dedupe: ['react', 'react-dom', '@tanstack/react-query'],
  },
  build: {
    rolldownOptions: {
      output: {
        codeSplitting: {
          // All that the first screen needs stays together. Otherwise each part
          // that loads later cuts the code it shares with the first screen out
          // of it, into more files and more bytes than it saves.
          groups: [{ name: 'app', tags: ['$initial'] }],
        },
      },
    },
  },
  test: {
    exclude: [...configDefaults.exclude, 'e2e/**'],
    // Node 25+ defines its own global localStorage/sessionStorage (undefined
    // without --localstorage-file); vitest only copies window keys the global
    // lacks, so jsdom's storage would never be installed.
    execArgv: ['--no-experimental-webstorage'],
  },
  // Dev twin of the ADE worker's HTTP server (src/server.rs): the same
  // /ws proxy contract, bound on 0.0.0.0 like the binary so the dev server
  // is reachable from containers/LAN. The binary's proxy additionally stamps
  // `metadata.internal = true` and `observable: false` on browser
  // `registerfunction` frames. This proxy stays a dumb pipe: the current
  // bundle stamps `internal` itself (src/lib/iii-client.ts), and in dev a
  // page's functions on this worker's engine stay observable by other workers.
  server: {
    host: '0.0.0.0',
    allowedHosts: true,
    proxy: {
      // iii-browser-sdk hits ws(s)://${host}/ws by default; the proxy
      // forwards to the engine WebSocket. In prod the `ade` worker
      // exposes the same /ws contract.
      '/ws': {
        target: ENGINE_URL,
        ws: true,
        changeOrigin: false,
        rewrite: (path) => path.replace(/^\/ws/, ''),
        // Only a direct page of this dev server may open the socket (see
        // directPageOrNoOrigin); `false` answers 404. The engine refuses a
        // browser Origin on a listener without rbac, so the header is then
        // dropped, as the binary's proxy dials without one.
        bypass: (req) =>
          directPageOrNoOrigin(
            req.headers.origin,
            typeof req.headers.host === 'string' ? req.headers.host : undefined,
          )
            ? undefined
            : false,
        configure: (proxy) => {
          proxy.on('proxyReqWs', (proxyReq) => proxyReq.removeHeader('origin'))
        },
      },
      // Injected UI assets are registered with (and served by) the ADE
      // WORKER, not this dev server — proxy the asset routes to it so the
      // injectable-UI dev loop works against `vite dev` too. (`/vendor/*`
      // needs no proxy: the shims live in public/ and Vite serves them.)
      '/ui': {
        target: process.env.III_CONSOLE_URL ?? 'http://127.0.0.1:3113',
        changeOrigin: true,
        // The ADE lets a browser keep these for good. Not here: an override
        // added later answers under the same `?v=`, and must be asked for.
        configure: (proxy) => {
          proxy.on('proxyRes', (response, request) => {
            // This entry also serves `/ui-files/`, which no override answers.
            if (request.url?.startsWith('/ui/'))
              response.headers['cache-control'] = 'no-cache'
          })
        },
      },
      '/runtime': {
        target: process.env.III_CONSOLE_URL ?? 'http://127.0.0.1:3113',
        changeOrigin: true,
      },
      // iii Cloud (sign-in, computers, a computer's relayed engine socket)
      // lives on the ADE worker, which holds the session. Its routes check
      // that Origin matches Host, so the Host stays the page's own.
      '/cloud': {
        target: process.env.III_CONSOLE_URL ?? 'http://127.0.0.1:3113',
        ws: true,
        changeOrigin: false,
      },
    },
  },
})
