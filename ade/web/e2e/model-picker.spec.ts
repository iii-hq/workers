/// <reference lib="dom" />

import { fileURLToPath, URL } from 'node:url'
import { expect, type Page, test } from '@playwright/test'
import tailwindcss from '@tailwindcss/vite'
import react from '@vitejs/plugin-react'
import { build, type Rollup } from 'vite'

// The picker taken over from T3 Code in a real browser, without an engine:
// only a browser lays it out, moves the focus and draws what is in sight.
const ADE = 'http://ade.test'
const web = (path: string) =>
  fileURLToPath(new URL(`../${path}`, import.meta.url))

// One build for the file: the tests share a worker.
test.describe.configure({ mode: 'default' })
test.use({
  channel: process.env.CONSOLE_E2E_BROWSER_CHANNEL,
  video: 'off',
  actionTimeout: 5_000,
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
      rollupOptions: { input: web('e2e/model-picker.fixture.tsx') },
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
    `<!doctype html><html data-theme="dark"><head><meta name="viewport" content="width=device-width,initial-scale=1">${head}</head><body class="bg-bg text-ink font-sans"><div id="root"></div></body></html>`,
  )
})

const TYPES: Record<string, string> = {
  js: 'text/javascript',
  css: 'text/css',
  svg: 'image/svg+xml',
}

async function openPage(page: Page, query: string) {
  page.on('pageerror', (error) => {
    throw error
  })
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await page.route('**/*', async (route) => {
    const url = new URL(route.request().url())
    const body = url.origin === ADE ? files.get(url.pathname) : undefined
    if (body === undefined) return route.fulfill({ status: 404 })
    return route.fulfill({
      contentType: TYPES[url.pathname.split('.').pop() ?? ''] ?? 'text/html',
      body: typeof body === 'string' ? body : Buffer.from(body),
    })
  })
  await page.goto(`${ADE}/${query}`)
}

const TRIGGER = '[data-model-picker-trigger]'
const BOX = '[data-slot="popover-content"]'
const SEARCH = 'Search models...'

async function openPicker(page: Page, query = '') {
  await openPage(page, query)
  await page.locator(TRIGGER).click()
  await expect(page.getByPlaceholder(SEARCH)).toBeVisible()
}

async function boxOf(page: Page, selector = BOX) {
  await page.evaluate(async () => {
    await new Promise((done) => requestAnimationFrame(done))
    await new Promise((done) => requestAnimationFrame(done))
    await Promise.all(
      document
        .getAnimations()
        .map((animation) => animation.finished.catch(() => undefined)),
    )
  })
  const box = await page.locator(selector).boundingBox()
  if (!box) throw new Error('the picker is not open')
  return box
}
const tab = (page: Page, name: string) =>
  page.locator(`[data-model-picker-sidebar] button[aria-label^="${name}"]`)
const option = (page: Page, slug: string) =>
  page.locator(`[data-model-option="${slug}"]`)
const shot = (page: Page, name: string) =>
  process.env.PICKER_SHOTS
    ? page.screenshot({ path: `${process.env.PICKER_SHOTS}/${name}.png` })
    : undefined

test.beforeEach(({ page }) =>
  page.setViewportSize({ width: 1180, height: 760 }),
)

test('the popup keeps its box on every tab and in a search', async ({
  page,
}) => {
  await openPicker(page)
  const box = await boxOf(page)
  await shot(page, 'iii')
  for (const name of ['Codex', 'Grok', 'Favorites', 'iii']) {
    await tab(page, name).click()
    expect(await boxOf(page), name).toEqual(box)
    await shot(page, name.toLowerCase())
  }
  for (const text of ['model', 'astra', 'nothing here', '']) {
    await page.getByPlaceholder(SEARCH).fill(text)
    expect(await boxOf(page), text).toEqual(box)
  }
})

test('a harness, its model and the effort by keyboard alone', async ({
  page,
}) => {
  await openPage(page, '')
  await page.locator(TRIGGER).focus()
  await page.keyboard.press('Enter')
  await expect(page.getByPlaceholder(SEARCH)).toBeFocused()
  await page.keyboard.press('ArrowLeft')
  await expect(tab(page, 'iii')).toBeFocused()
  await page.keyboard.press('ArrowDown')
  await expect(tab(page, 'Codex')).toBeFocused()
  await page.keyboard.press('Enter')
  await expect(page.getByPlaceholder(SEARCH)).toBeFocused()
  // The new tab marks its first row, and Enter takes the one that is marked.
  await expect(option(page, 'codex::astra')).toHaveAttribute(
    'data-highlighted',
    '',
  )
  await page.keyboard.press('ArrowDown')
  await page.keyboard.press('Enter')
  await expect(page.locator('[data-effort-level="Medium"]')).toBeFocused()
  await page.keyboard.press('ArrowDown')
  await page.keyboard.press('Enter')
  await page.keyboard.press('Escape')
  await expect(page.locator(BOX)).toHaveCount(0)
  await expect(page.locator(TRIGGER)).toBeFocused()
  await expect(page.locator(TRIGGER)).toHaveAttribute(
    'aria-label',
    /GPT-6 Sol, High, Codex/,
  )
})

test('Enter right after opening takes no model nobody chose', async ({
  page,
}) => {
  await openPicker(page)
  await tab(page, 'Codex').click()
  await option(page, 'codex::sol').locator('[data-model-star]').click()
  await page.keyboard.press('Escape')
  await page.keyboard.press('Escape')
  await expect(page.locator(BOX)).toHaveCount(0)
  await page.locator(TRIGGER).click()
  await expect(option(page, 'codex::sol')).toBeVisible()
  await shot(page, 'opens-on-favorites')
  await page.keyboard.press('Enter')
  await expect(page.locator(TRIGGER)).toHaveAttribute(
    'aria-label',
    /Acme model 1,/,
  )
})

test('Ultracode and the context window are a click away', async ({ page }) => {
  await openPicker(page)
  await tab(page, 'Claude Code').click()
  await option(page, 'claude::opus').click()
  const box = await boxOf(page)
  await page.getByRole('button', { name: 'Ultracode' }).click()
  await page.locator('[data-effort-level="Max"]').click()
  await page.getByRole('button', { name: 'Context window: 200k' }).click()
  await page.getByRole('menuitemradio', { name: '1M' }).click()
  await shot(page, 'claude')
  expect(await boxOf(page)).toEqual(box)
  await expect(page.locator(TRIGGER)).toHaveAttribute(
    'aria-label',
    /Opus 5.6, Max · 1M · Show thinking Off · Ultracode, Claude Code/,
  )
})

test('⌘2 picks the second row, and the arrows bring a far one into sight', async ({
  page,
}) => {
  await openPicker(page)
  await page.keyboard.press('ControlOrMeta+2')
  await expect(page.locator(TRIGGER)).toHaveAttribute(
    'aria-label',
    /Acme model 2,/,
  )
  await page.getByPlaceholder(SEARCH).focus()
  for (let i = 0; i < 17; i += 1) await page.keyboard.press('ArrowDown')
  await expect(page.locator('[data-highlighted]')).toBeInViewport({ ratio: 1 })
})

test('without options it stays in a short or a narrow window, and its list scrolls', async ({
  page,
}) => {
  for (const [width, height] of [
    [1180, 760],
    [1180, 300],
    [430, 760],
    [340, 300],
  ]) {
    await page.setViewportSize({ width, height })
    await openPicker(page, '?plain')
    await tab(page, 'iii').click()
    const box = await boxOf(page)
    expect(box.y, `${width}x${height}`).toBeGreaterThanOrEqual(0)
    expect(box.y + box.height).toBeLessThanOrEqual(height)
    expect(box.x).toBeGreaterThanOrEqual(0)
    expect(box.x + box.width).toBeLessThanOrEqual(width)
    const list = await page.locator('[data-model-picker-content]').boundingBox()
    expect(list?.height).toBeLessThanOrEqual(box.height)
    expect(list?.width).toBeGreaterThan(box.width - 4)
    // Every row can be reached: the list scrolls to its last one.
    await page.keyboard.press('ArrowUp')
    await expect(page.locator('[data-highlighted]')).toBeInViewport({
      ratio: 1,
    })
  }
})

test('on a phone the effort is under the list, nothing wider than the screen', async ({
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await openPicker(page)
  await shot(page, 'phone')
  const box = await boxOf(page)
  expect(box.x).toBeGreaterThanOrEqual(0)
  expect(box.x + box.width).toBeLessThanOrEqual(390)
  expect(box.width).toBeGreaterThan(360)
  const list = await page.locator('[data-model-picker-content]').boundingBox()
  const levels = await page.locator('[data-model-picker-effort]').boundingBox()
  expect(levels?.y).toBeGreaterThanOrEqual(
    (list?.y ?? 0) + (list?.height ?? 0) - 1,
  )
})
