import { fileURLToPath, URL } from 'node:url'
import type { Page, Route } from '@playwright/test'
import tailwindcss from '@tailwindcss/vite'
import react from '@vitejs/plugin-react'
import { build, type Rollup } from 'vite'

/** Real components in a real browser, without an engine: `<name>.fixture.tsx`
 *  is built once for a file of tests and answered from memory. */
export type FixtureFiles = Map<string, string | Uint8Array>

const web = (path: string) =>
  fileURLToPath(new URL(`../${path}`, import.meta.url))

export async function buildFixture(name: string): Promise<FixtureFiles> {
  const files: FixtureFiles = new Map()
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
      rollupOptions: { input: web(`e2e/${name}.fixture.tsx`) },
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
    `<!doctype html><html data-theme="dark"><head>${head}</head><body class="bg-bg text-ink font-sans"><div id="root"></div></body></html>`,
  )
  return files
}

const TYPES: Record<string, string> = {
  js: 'text/javascript',
  css: 'text/css',
  svg: 'image/svg+xml',
}

/** Answers `origin` from `files`; `elsewhere` answers every other request. */
export async function serveFixture(
  page: Page,
  origin: string,
  files: FixtureFiles,
  elsewhere: (url: URL, route: Route) => Promise<void> = (_url, route) =>
    route.abort(),
): Promise<void> {
  await page.route('**/*', async (route) => {
    const url = new URL(route.request().url())
    if (url.origin !== origin) return elsewhere(url, route)
    const body = files.get(url.pathname)
    if (body === undefined) return route.fulfill({ status: 404 })
    return route.fulfill({
      contentType: TYPES[url.pathname.split('.').pop() ?? ''] ?? 'text/html',
      body: typeof body === 'string' ? body : Buffer.from(body),
    })
  })
}
