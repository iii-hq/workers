import { readFile } from 'node:fs/promises'
import { join } from 'node:path'
import type { Page } from '@playwright/test'
import { build } from 'esbuild'

const here = join(process.cwd(), 'browser-tests')
const consoleSource = join(here, '../../../ade/web/src')
const bundled = build({
  entryPoints: [join(here, 'page.tsx')],
  bundle: true,
  write: false,
  outdir: 'out',
  jsx: 'automatic',
  define: { 'process.env.NODE_ENV': '"production"' },
  alias: { '@': consoleSource },
  plugins: [
    {
      name: 'console-controls',
      // The module itself only: what the console imports of it are subpaths.
      setup: ({ onResolve }) =>
        onResolve({ filter: /^@iii-dev\/console-ui$/ }, () => ({ path: join(here, 'console-controls.ts') })),
    },
  ],
}).then(({ outputFiles }) => outputFiles.find(({ path }) => path.endsWith('.js'))!.text)

const HTML = `<!doctype html>
<meta name="viewport" content="width=device-width">
<link rel="stylesheet" href="/s.css">
<style>
  body { margin: 0 }
  #root { height: 600px }
  #more { height: 3000px }
  /* what the console's utility classes do for a dialog */
  [data-slot=dialog-overlay] { position: fixed; inset: 0 }
  [data-slot=dialog-content] { position: fixed; inset: 10px; background: white }
  [data-slot=dialog-content] .iii-draw { height: 85% }
</style>
<div id="root"></div>
<div id="more"></div>
<script src="/p.js"></script>`

/** The test page, answered from here: no server, and nothing else is reached. */
export async function openPage(page: Page): Promise<void> {
  const [script, styles] = await Promise.all([bundled, readFile(join(here, '../src/styles.css'), 'utf8')])
  const files = new Map([
    ['/', { contentType: 'text/html', body: HTML }],
    ['/s.css', { contentType: 'text/css', body: styles }],
    ['/p.js', { contentType: 'text/javascript; charset=utf-8', body: script }],
  ])
  await page.route('http://**/*', (route) => {
    const file = files.get(new URL(route.request().url()).pathname)
    return file ? route.fulfill(file) : route.abort()
  })
  await page.goto('http://draw.test/')
}
