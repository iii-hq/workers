/// <reference lib="dom" />

import { fileURLToPath, URL } from 'node:url'
import { expect, type Page, test } from '@playwright/test'
import tailwindcss from '@tailwindcss/vite'
import react from '@vitejs/plugin-react'
import { build, type Rollup } from 'vite'

// The real controls in a real browser, no engine: only a browser says what
// fades while the page changes its colors.
const ADE = 'http://ade.test'
const web = (path: string) =>
  fileURLToPath(new URL(`../${path}`, import.meta.url))

// One build for the file: the tests share a worker.
test.describe.configure({ mode: 'default' })
test.use({
  channel: process.env.CONSOLE_E2E_BROWSER_CHANNEL,
  video: 'off',
  viewport: { width: 1000, height: 640 },
  colorScheme: 'light',
  contextOptions: { reducedMotion: 'no-preference' },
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
      rollupOptions: { input: web('e2e/theme-switch.fixture.tsx') },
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
    `<!doctype html><html><head>${head}</head><body class="font-sans"><div id="root"></div></body></html>`,
  )
})

const TYPES: Record<string, string> = {
  js: 'text/javascript',
  css: 'text/css',
  svg: 'image/svg+xml',
}

async function open(page: Page): Promise<void> {
  await page.route('**/*', async (route) => {
    const url = new URL(route.request().url())
    const body = url.origin === ADE ? files.get(url.pathname) : undefined
    if (body === undefined) return route.abort()
    const type = TYPES[url.pathname.split('.').pop() ?? ''] ?? 'text/html'
    return route.fulfill({
      contentType: type,
      body: typeof body === 'string' ? body : Buffer.from(body),
    })
  })
  await page.goto(`${ADE}/`)
  await expect(page.getByRole('radiogroup', { name: 'Theme' })).toBeVisible()
  // The menu that stood out most: it lies open while the page changes.
  await page.getByRole('combobox', { name: 'Contrast' }).click()
  await expect(page.getByRole('listbox')).toBeVisible()
  await page.waitForTimeout(400)
  await page.evaluate(watch)
}

interface Watched extends Window {
  /** The colors of everything on the page in each frame since the change. */
  drawn: string[][]
  fading: () => string[]
}

/** Counts from the frame in which `<html>` changes. Runs in the page. */
function watch() {
  const page = window as unknown as Watched
  const all = [...document.querySelectorAll('body, body *')]
  const colors = () =>
    all.map((element) => {
      const style = getComputedStyle(element)
      return `${element.tagName} ${element.textContent?.slice(0, 20)}: ${style.backgroundColor} ${style.color} ${style.borderTopColor}`
    })
  page.drawn = []
  page.fading = () =>
    document
      .getAnimations()
      .filter((one) => one instanceof CSSTransition)
      .map((one) => (one as CSSTransition).transitionProperty)
  const next = () => {
    page.drawn.push(colors())
    if (page.drawn.length < 60) requestAnimationFrame(next)
  }
  new MutationObserver((_, observer) => {
    observer.disconnect()
    requestAnimationFrame(next)
  }).observe(document.documentElement, {
    attributes: true,
    attributeFilter: ['data-theme', 'data-contrast'],
  })
}

/** Nothing on the page has another color later than in the first frame. */
async function changedInOneFrame(page: Page) {
  await page.waitForFunction(
    () => (window as unknown as Watched).drawn.length === 60,
  )
  const late = await page.evaluate(() => {
    const { drawn } = window as unknown as Watched
    const last = drawn[59]
    return drawn.flatMap((frame, at) =>
      frame.flatMap((color, i) =>
        color === last[i] ? [] : [`frame ${at + 1}: ${color}`],
      ),
    )
  })
  expect(late.slice(0, 5)).toEqual([])
}

test('light turns dark in one frame, and transitions are back after it', async ({
  page,
}) => {
  await open(page)
  await page.evaluate(() => {
    ;(
      window as unknown as { applyThemePreference(to: string): void }
    ).applyThemePreference('dark')
  })
  await changedInOneFrame(page)
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark')

  // The same change without the pause does fade, so this test would see it.
  const fading = await page.evaluate(async () => {
    document.documentElement.dataset.theme = 'light'
    await new Promise((done) => requestAnimationFrame(done))
    return (window as unknown as Watched).fading()
  })
  expect(fading).toContain('background-color')
})

test('so it does when the device turns dark', async ({ page }) => {
  await open(page)
  await page.emulateMedia({ colorScheme: 'dark' })
  await changedInOneFrame(page)
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark')
})

test('so does the contrast', async ({ page }) => {
  await open(page)
  await page.evaluate(() => {
    ;(
      window as unknown as { writeAppearance(to: object): void }
    ).writeAppearance({ contrast: 'more' })
  })
  await changedInOneFrame(page)
  await expect(page.locator('html')).toHaveAttribute('data-contrast', 'more')
})

test('the disc of the theme switch still slides', async ({ page }) => {
  await open(page)
  await page.keyboard.press('Escape')
  // Both in one call: the slide is over before a second one gets there.
  const moving = await page
    .getByRole('radio', { name: 'Dark theme' })
    .evaluate(async (dark: HTMLElement) => {
      dark.click()
      await new Promise((done) => requestAnimationFrame(done))
      const disc = document.querySelector('[data-keeps-moving]')
      return disc?.getAnimations().length
    })
  expect(moving).toBe(1)
})
