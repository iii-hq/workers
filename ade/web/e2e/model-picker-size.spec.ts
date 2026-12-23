/// <reference lib="dom" />

import { fileURLToPath, URL } from 'node:url'
import { expect, type Page, test } from '@playwright/test'
import tailwindcss from '@tailwindcss/vite'
import react from '@vitejs/plugin-react'
import { build, type Rollup } from 'vite'

// The real picker in a real browser, no engine: only a browser lays it out,
// and the picker's box must not move or resize while someone uses it.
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
      rollupOptions: { input: web('e2e/model-picker-size.fixture.tsx') },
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

async function openPicker(page: Page, query = '') {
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
  await page.locator('button[aria-label^="model"]').click()
  await expect(page.getByLabel('filter models')).toBeVisible()
}

const DESKTOP_BOX = '[data-slot="dropdown-menu-content"]'
const PHONE_BOX = '[role="dialog"]'

/** Where the box is once every animation in the page has ended. */
async function boxOf(page: Page, selector: string) {
  await page.evaluate(async () => {
    const frame = () => new Promise((done) => requestAnimationFrame(done))
    await frame()
    await frame()
    await Promise.all(
      document.getAnimations().map((animation) =>
        // An endless one (a spinner) never finishes and moves no box.
        animation.effect?.getComputedTiming().iterations === Infinity
          ? undefined
          : animation.finished.catch(() => undefined),
      ),
    )
  })
  const box = await page.locator(selector).boundingBox({ timeout: 5_000 })
  if (!box) throw new Error('the picker is not open')
  return box
}

/** Each step of a walk through the picker leaves the box where it was. */
async function walk(
  page: Page,
  selector: string,
  steps: Array<[string, () => Promise<unknown>]>,
) {
  const first = await boxOf(page, selector)
  const seen: Record<string, unknown> = {}
  const expected: Record<string, unknown> = {}
  for (const [name, step] of steps) {
    await step()
    seen[name] = await boxOf(page, selector)
    expected[name] = first
  }
  expect(seen).toEqual(expected)
}

/** The search and the footer stay where they are too, not just the box. */
const FRAME = ['[aria-label="filter models"]', '[aria-label="Add a provider"]']

async function frameOf(page: Page) {
  const tops: number[] = []
  for (const part of FRAME) {
    const box = await page.locator(part).boundingBox({ timeout: 5_000 })
    if (!box) throw new Error(`${part} is not shown`)
    tops.push(box.y)
  }
  return tops
}

const search = (page: Page, text: string) => () =>
  page.getByLabel('filter models').fill(text)
const back = (page: Page) => () =>
  page.getByRole('button', { name: 'back to models' }).click()

for (const [name, size, query] of [
  ['above the trigger', { width: 1280, height: 900 }, ''],
  ['below the trigger', { width: 1280, height: 900 }, '?at=top'],
  ['in a short window', { width: 1280, height: 520 }, ''],
] as const) {
  test(`the picker keeps its box on every page: ${name}`, async ({ page }) => {
    await page.setViewportSize(size)
    await openPicker(page, query)
    const allModels = page.getByRole('button', { name: /^All models/ })
    await walk(page, DESKTOP_BOX, [
      ['all models', () => allModels.click()],
      ['all models folded', () => allModels.click()],
      ['a search with many matches', search(page, 'model')],
      ['a search with one match', search(page, 'cobalt model 3')],
      ['a search with none', search(page, 'nothing here')],
      ['the search cleared', search(page, '')],
      [
        'add a provider',
        () => page.getByRole('button', { name: 'Add a provider' }).click(),
      ],
      ['back from it', back(page)],
      [
        "a provider's settings",
        async () => {
          await allModels.click()
          await page
            .locator('[data-provider-group="cobalt"]')
            .getByRole('button', { name: 'Configure' })
            .click()
        },
      ],
      ['back from them', back(page)],
    ])
  })
}

test('opening All models scrolls the list, not the picker', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 })
  await openPicker(page)
  await boxOf(page, DESKTOP_BOX)
  const first = await frameOf(page)
  const allModels = page.getByRole('button', { name: /^All models/ })
  await allModels.click()
  await boxOf(page, DESKTOP_BOX)
  expect(await frameOf(page)).toEqual(first)
  // The arrows walk the whole catalog without moving it either.
  await page.getByLabel('filter models').press('End')
  await boxOf(page, DESKTOP_BOX)
  expect(await frameOf(page)).toEqual(first)
  await expect(
    page.locator('[data-model-row="all:cobalt::model-3"]'),
  ).toBeInViewport({ ratio: 1 })
})

test('the picker opens at one size whatever effort the model takes', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 900 })
  await openPicker(page)
  const withSlider = await boxOf(page, DESKTOP_BOX)
  await search(page, 'acme model 3')()
  await page.locator('[data-model-option="acme::model-3"]').click()
  await expect(page.locator(DESKTOP_BOX)).toHaveCount(0)
  await page.locator('button[aria-label^="model"]').click()
  await expect(page.getByText('Fixed for this model')).toBeVisible()
  const fixed = await boxOf(page, DESKTOP_BOX)
  expect({ y: fixed.y, height: fixed.height }).toEqual({
    y: withSlider.y,
    height: withSlider.height,
  })
})

test('the phone sheet keeps its box on every page', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await openPicker(page)
  await walk(page, PHONE_BOX, [
    ['a search with one match', search(page, 'cobalt model 3')],
    ['a search with none', search(page, 'nothing here')],
    ['the search cleared', search(page, '')],
    [
      'add a provider',
      () => page.getByRole('button', { name: 'Add a provider' }).click(),
    ],
    ['back from it', back(page)],
    [
      "a provider's settings",
      () =>
        page
          .locator('[data-provider-group="acme"]')
          .getByRole('button', { name: 'Configure' })
          .click(),
    ],
    ['back from them', back(page)],
  ])
})
