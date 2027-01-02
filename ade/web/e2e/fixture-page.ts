import { fileURLToPath, URL } from 'node:url'
import type { Route } from '@playwright/test'
import tailwindcss from '@tailwindcss/vite'
import react from '@vitejs/plugin-react'
import { build, type Rollup } from 'vite'

const web = (path: string) =>
  fileURLToPath(new URL(`../${path}`, import.meta.url))

const TYPES: Record<string, string> = {
  js: 'text/javascript',
  css: 'text/css',
  svg: 'image/svg+xml',
}

/**
 * Real components in a real browser, without an engine: builds one
 * `e2e/*.fixture.tsx` with the console's styles as a page of its own, and
 * answers a request for one of its files.
 */
export async function fixturePage(
  fixture: string,
  theme: 'dark' | 'light',
): Promise<(route: Route) => Promise<void>> {
  const files = new Map<string, string | Uint8Array>()
  const result = (await build({
    configFile: false,
    root: web('.'),
    base: './',
    publicDir: false,
    logLevel: 'error',
    plugins: [react(), tailwindcss()],
    resolve: { alias: { '@': web('src') }, dedupe: ['react', 'react-dom'] },
    build: {
      write: false,
      minify: false,
      rollupOptions: { input: web(`e2e/${fixture}`) },
    },
  })) as Rollup.RollupOutput
  let head = ''
  for (const file of result.output) {
    files.set(
      `/${file.fileName}`,
      file.type === 'chunk' ? file.code : file.source,
    )
    if (file.type === 'chunk' && file.isEntry) {
      head += `<script type="module" src="./${file.fileName}"></script>`
    } else if (file.fileName.endsWith('.css')) {
      head += `<link rel="stylesheet" href="./${file.fileName}">`
    }
  }
  files.set(
    '/',
    `<!doctype html><html data-theme="${theme}"><head>${head}</head><body class="bg-bg text-ink font-sans"><div id="root"></div></body></html>`,
  )
  return (route) => {
    const { pathname } = new URL(route.request().url())
    const body = files.get(pathname)
    if (body === undefined) return route.fulfill({ status: 404 })
    return route.fulfill({
      contentType: TYPES[pathname.split('.').pop() ?? ''] ?? 'text/html',
      body: typeof body === 'string' ? body : Buffer.from(body),
    })
  }
}
