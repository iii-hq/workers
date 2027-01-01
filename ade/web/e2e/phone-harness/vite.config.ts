import { readFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { fileURLToPath, URL } from 'node:url'
import tailwindcss from '@tailwindcss/vite'
import react from '@vitejs/plugin-react'
import { defineConfig, type Plugin } from 'vite'

/*
 * The phone harness: the real App over an in-memory engine (engine.ts), with
 * HMR on src. It has no proxy, so nothing here can reach an engine or an ADE.
 */

const WORKERS = new URL('../../../../', import.meta.url)
const path = (from: string) => fileURLToPath(new URL(from, import.meta.url))

/** The shared modules the page's import map serves, exact matches only. */
const SHARED =
  /^(react|react-dom|react-dom\/client|react\/jsx-runtime|@iii-dev\/console-ui|@iii-workers\/icons|lucide-react)$/

/**
 * A worker's own interface (`<worker>/ui`), built from its source on each
 * request and kept in memory: the question card and the context meter of the
 * chat live in `harness/ui`, not in this app.
 */
async function workerAsset(scope: string, file: string) {
  const root = fileURLToPath(new URL(`${scope}/ui/`, WORKERS))
  const require = createRequire(`${root}package.json`)
  const esbuild = require('esbuild')
  const script = file === 'page.js'
  const built = await esbuild.build({
    absWorkingDir: root,
    entryPoints: [script ? 'page.tsx' : 'styles.css'],
    bundle: true,
    format: 'esm',
    jsx: 'automatic',
    logLevel: 'silent',
    write: false,
    outdir: 'dist',
    plugins: [
      {
        name: 'shared',
        setup(build: {
          onResolve: (
            options: { filter: RegExp },
            callback: (args: { path: string }) => object,
          ) => void
        }) {
          build.onResolve({ filter: SHARED }, (args) => ({
            path: args.path,
            external: true,
          }))
        },
      },
    ],
  })
  return built.outputFiles[0].text as string
}

function harnessPage(): Plugin {
  return {
    name: 'phone-harness-page',
    configureServer(server) {
      server.middlewares.use(async (request, response, next) => {
        const url = new URL(request.url ?? '/', 'http://localhost')
        if (url.pathname === '/' || url.pathname === '/index.html') {
          const html = readFileSync(path('./index.html'), 'utf8')
          response.setHeader('Content-Type', 'text/html')
          response.setHeader('Cache-Control', 'no-store')
          response.end(await server.transformIndexHtml(url.pathname, html))
          return
        }
        const asset = /^\/ui\/([a-z0-9-]+)\/(page\.js|styles\.css)$/.exec(
          url.pathname,
        )
        if (asset) {
          try {
            const text = await workerAsset(asset[1], asset[2])
            response.setHeader(
              'Content-Type',
              asset[2] === 'page.js' ? 'text/javascript' : 'text/css',
            )
            response.setHeader('Cache-Control', 'no-store')
            response.end(text)
          } catch (error) {
            response.statusCode = 500
            response.end(String(error))
          }
          return
        }
        if (url.pathname === '/runtime') {
          response.setHeader('Content-Type', 'application/json')
          response.end('{"namespace":null}')
          return
        }
        // What the ADE worker serves. There is none here: say so, rather than
        // hand back the page (Vite's answer to an unknown path).
        if (/^\/(ws|ui|ui-files|cloud)(\/|$)/.test(url.pathname)) {
          response.statusCode = 404
          response.end('phone harness: no ADE worker')
          return
        }
        next()
      })
    },
  }
}

export default defineConfig({
  root: path('../..'),
  cacheDir: path('../../node_modules/.vite-phone-harness'),
  plugins: [harnessPage(), react(), tailwindcss()],
  resolve: {
    alias: { '@': path('../../src') },
    dedupe: ['react', 'react-dom', '@tanstack/react-query'],
  },
  optimizeDeps: { entries: ['e2e/phone-harness/main.tsx'] },
  server: { host: '127.0.0.1', port: 4190, strictPort: true },
})
