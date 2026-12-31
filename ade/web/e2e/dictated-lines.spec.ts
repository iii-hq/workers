/// <reference lib="dom" />

import { fileURLToPath, URL } from 'node:url'
import { expect, type Page, test } from '@playwright/test'
import tailwindcss from '@tailwindcss/vite'
import react from '@vitejs/plugin-react'
import { build, type Rollup } from 'vite'

// A dictation tool of the system writes several lines at once, and what is
// typed next goes behind them. Only a browser misplaces the caret there.
const ADE = 'https://ade.test'
const web = (path: string) =>
  fileURLToPath(new URL(`../${path}`, import.meta.url))

// One build for the file: the tests share a worker.
test.describe.configure({ mode: 'default' })
test.use({ video: 'off', actionTimeout: 5_000 })

const files = new Map<string, string | Uint8Array>()

test.beforeAll(async () => {
  test.setTimeout(240_000)
  const { output } = (await build({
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
      rollupOptions: { input: web('e2e/dictated-lines.fixture.tsx') },
    },
  })) as Rollup.RollupOutput
  let head = ''
  for (const file of output) {
    const isCode = file.type === 'chunk'
    files.set(`/${file.fileName}`, isCode ? file.code : file.source)
    if (isCode && file.isEntry) {
      head += `<script type="module" src="./${file.fileName}"></script>`
    } else if (file.fileName.endsWith('.css')) {
      head += `<link rel="stylesheet" href="./${file.fileName}">`
    }
  }
  files.set('/', `<!doctype html>${head}<div id="root"></div>`)
})

const TYPES: Record<string, string> = {
  js: 'text/javascript',
  css: 'text/css',
}

test.beforeEach(async ({ page }) => {
  await page.route('**/*', async (route) => {
    const url = new URL(route.request().url())
    const body = url.origin === ADE ? files.get(url.pathname) : undefined
    if (body === undefined) return route.fulfill({ status: 404 })
    return route.fulfill({
      contentType: TYPES[url.pathname.split('.').pop() ?? ''] ?? 'text/html',
      body: typeof body === 'string' ? body : Buffer.from(body),
    })
  })
})

const editor = (page: Page) => page.locator('[contenteditable="true"]')
const draft = (page: Page) => page.locator('[data-draft]')
async function dictate(page: Page, text: string) {
  const client = await page.context().newCDPSession(page)
  await client.send('Input.insertText', { text })
}

for (const [what, text, all, left] of [
  ['in an empty draft', '', false, 'First.\n\nSecond.X'],
  ['behind a sentence', 'One.', false, 'One.First.\n\nSecond.X'],
  ['over a selected draft', 'Old', true, 'First.\n\nSecond.X'],
] as const) {
  test(`typing goes on behind dictated lines ${what}`, async ({ page }) => {
    await page.goto(`${ADE}/?draft=${text}`)
    await editor(page).click()
    await page.keyboard.press(all ? 'ControlOrMeta+a' : 'ControlOrMeta+End')
    await dictate(page, 'First.\n\nSecond.')
    await expect(draft(page)).toContainText('Second.')
    await page.keyboard.type('X')
    await expect(draft(page)).toHaveText(JSON.stringify(left))
    // The X, then all the lines.
    await page.keyboard.press('ControlOrMeta+z')
    await page.keyboard.press('ControlOrMeta+z')
    await expect(draft(page)).toHaveText(JSON.stringify(text))
  })
}

for (const said of ['please', 'one\ntwo']) {
  test(`${JSON.stringify(said)} goes behind a file that was clicked`, async ({
    page,
  }) => {
    await page.goto(`${ADE}/?draft=see%20%20now&file`)
    const chip = editor(page).locator('[data-attachment-node]')
    await chip.click()
    await dictate(page, said)
    await expect(draft(page)).toHaveText(JSON.stringify(`see ${said} now`))
    await expect(chip).toBeVisible()
  })
}
