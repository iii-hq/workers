/// <reference lib="dom" />

import { fileURLToPath, URL } from 'node:url'
import { expect, test } from '@playwright/test'
import tailwindcss from '@tailwindcss/vite'
import react from '@vitejs/plugin-react'
import { build, type Rollup } from 'vite'

// The real composer in a real browser with touch, no engine: only that says
// whether a tap gets its click. Chromium gives it either way; run this with
// `--browser=webkit` to see what Safari's engine does.
const ADE = 'http://ade.test'
const web = (path: string) =>
  fileURLToPath(new URL(`../${path}`, import.meta.url))

// One build for the file: the tests share a worker.
test.describe.configure({ mode: 'default' })
test.use({
  channel: process.env.CONSOLE_E2E_BROWSER_CHANNEL,
  video: 'off',
  viewport: { width: 390, height: 844 },
  hasTouch: true,
})

const files = new Map<string, string | Uint8Array>()

test.beforeAll(async () => {
  test.setTimeout(240_000)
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
      rollupOptions: { input: web('e2e/composer-taps.fixture.tsx') },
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
})

const TYPES: Record<string, string> = {
  js: 'text/javascript',
  css: 'text/css',
  svg: 'image/svg+xml',
}

test('a tap on a button of the row arrives and leaves the caret, and Send sends', async ({
  page,
}) => {
  await page.route('**/*', async (route) => {
    const { origin, pathname } = new URL(route.request().url())
    const file = origin === ADE ? files.get(pathname) : undefined
    if (file === undefined) return route.abort()
    const type = TYPES[pathname.split('.').at(-1) ?? ''] ?? 'text/html'
    await route.fulfill({
      contentType: type,
      body: typeof file === 'string' ? file : Buffer.from(file),
    })
  })
  await page.goto(`${ADE}/`)
  const field = page.getByLabel('message composer')
  await field.tap()
  await expect(field).toBeFocused()

  await page.getByRole('button', { name: 'Press me' }).tap()
  await expect(page.getByTestId('presses')).toHaveText('1')
  await expect(field).toBeFocused()

  await field.pressSequentially('Add a test')
  await page.getByRole('button', { name: 'send message' }).tap()
  await expect(page.getByTestId('sent')).toHaveText('Add a test')

  // A sheet the row opened: its search takes the focus.
  await page.locator('.composer-mobile-model button').first().tap()
  const search = page.getByPlaceholder('Search models...')
  await search.tap()
  await expect(search).toBeFocused()
})
