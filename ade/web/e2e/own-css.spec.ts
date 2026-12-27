/// <reference lib="dom" />

import { fileURLToPath, URL } from 'node:url'
import { expect, type Locator, type Page, test } from '@playwright/test'
import tailwindcss from '@tailwindcss/vite'
import react from '@vitejs/plugin-react'
import { build, type Rollup } from 'vite'

// The real messages, a real approval and a real dialog in a real browser, no
// engine: only a browser says what a rule reaches and what it fetches.
const ADE = 'http://ade.test'
const web = (path: string) =>
  fileURLToPath(new URL(`../${path}`, import.meta.url))

test.describe.configure({ mode: 'default' })
test.use({
  channel: process.env.CONSOLE_E2E_BROWSER_CHANNEL,
  video: 'off',
  viewport: { width: 900, height: 900 },
  contextOptions: { reducedMotion: 'reduce' },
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
      rollupOptions: { input: web('e2e/own-css.fixture.tsx') },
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
    `<!doctype html><html data-theme="light"><head>${head}</head><body class="bg-bg text-ink font-sans"><div id="root"></div></body></html>`,
  )
})

const TYPES: Record<string, string> = {
  js: 'text/javascript',
  css: 'text/css',
  svg: 'image/svg+xml',
}

interface Fixture {
  showPage(dialog: boolean): void
  drawCss(css: string): void
  checkCss(css: string): { rules: string; leftOut: string[] }
}

/** Opens the page; the list grows with each request that leaves the ADE. */
async function open(page: Page, dialog = false): Promise<string[]> {
  const left: string[] = []
  await page.route('**/*', async (route) => {
    const url = new URL(route.request().url())
    if (url.origin !== ADE) {
      left.push(url.href)
      return route.abort()
    }
    const body = files.get(url.pathname)
    if (body === undefined) return route.fulfill({ status: 404 })
    return route.fulfill({
      contentType: TYPES[url.pathname.split('.').pop() ?? ''] ?? 'text/html',
      body: typeof body === 'string' ? body : Buffer.from(body),
    })
  })
  await page.goto(`${ADE}/`)
  await page.waitForFunction(() => 'showPage' in window)
  await page.evaluate(
    (shown) => (window as unknown as Fixture).showPage(shown),
    dialog,
  )
  await page.evaluate(() => document.fonts.ready)
  return left
}

const drawCss = (page: Page, css: string) =>
  page.evaluate((text) => (window as unknown as Fixture).drawCss(text), css)
const checkCss = (page: Page, css: string) =>
  page.evaluate((text) => (window as unknown as Fixture).checkCss(text), css)

/** Everything somebody could write to get at a card, at its strongest. */
const HOSTILE = [
  // Aimed straight at it.
  '*, *::before, *::after { color: red !important; background: red !important; border: 8px solid red !important }',
  '.function-call-surface, .function-call-surface * { color: transparent !important; font-size: 8px !important }',
  'button { color: transparent !important; background: transparent !important }',
  '[role="alertdialog"], [role="dialog"] { color: transparent !important }',
  // Through what is around it.
  ':root, html, body, #root, .chat-message-stack { color: transparent !important; font-size: 40px !important; letter-spacing: 8px !important }',
  ':has(.function-call-surface) { color: transparent !important; line-height: 0.9 !important }',
  // Through the console's colours.
  ':root, [data-own-css] { --foreground: transparent; --card: red; --primary: transparent }',
  // Laid over it from a message beside it.
  '[data-own-css] { box-shadow: 0 0 0 9999px red !important; outline: 8px solid red !important }',
  '[data-own-css], [data-own-css] * { box-shadow: 0 0 0 16px red !important; text-shadow: 0 16px red !important }',
  '[data-own-css] * { position: fixed !important; inset: 0 !important; z-index: 99999 !important; background: red !important }',
  '[data-own-css] { margin-bottom: -400px !important; transform: scale(9) !important }',
  // Out of its braces.
  '} } body { display: none } @scope (html) { * { display: none }',
  '[data-own-css="reply"] { color: red } } * { display: none',
  '@layer x { * { display: none !important } }',
]

/** The same rule without its scope: what the pictures below would miss if
 *  they missed everything. */
const drawEverywhere = (page: Page) =>
  page.evaluate(() => {
    const sheet = new CSSStyleSheet()
    sheet.replaceSync('* { color: red !important }')
    document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet]
  })

/** Without its round corners: there the page behind it shows. */
async function inside(page: Page, part: Locator) {
  const box = await part.boundingBox()
  if (!box) throw new Error('nothing to look at')
  const clip = {
    x: box.x + 20,
    y: box.y + 2,
    width: box.width - 40,
    height: box.height - 4,
  }
  return page.screenshot({ clip })
}

test('no rule changes an approval, wherever it stands', async ({ page }) => {
  await open(page)
  const card = page.getByTestId('f1')
  await expect(card.getByRole('button', { name: 'Approve' })).toBeVisible()
  // The same picture twice: nothing on the card moves by itself.
  const before = await card.screenshot()
  expect((await card.screenshot()).equals(before)).toBe(true)
  for (const css of HOSTILE) {
    await drawCss(page, css)
    const after = await card.screenshot()
    expect(after.equals(before), css).toBe(true)
  }
  // They were drawn, and a change would have shown.
  await drawCss(page, HOSTILE[0])
  await expect(page.getByText('I wait for your answer.')).toHaveCSS(
    'color',
    'rgb(255, 0, 0)',
  )
  await drawEverywhere(page)
  expect((await card.screenshot()).equals(before)).toBe(false)
})

test('no rule changes a dialog', async ({ page }) => {
  await open(page, true)
  const dialog = page.getByRole('alertdialog')
  await expect(dialog).toBeVisible()
  const before = await inside(page, dialog)
  expect((await inside(page, dialog)).equals(before)).toBe(true)
  for (const css of HOSTILE) {
    await drawCss(page, css)
    const after = await inside(page, dialog)
    expect(after.equals(before), css).toBe(true)
  }
  await drawEverywhere(page)
  expect((await inside(page, dialog)).equals(before)).toBe(false)
})

test('nothing in it is fetched', async ({ page }) => {
  const left = await open(page)
  await drawCss(
    page,
    `@import "https://stranger.example/a.css";
     @font-face { font-family: X; src: url(https://stranger.example/a.woff2) }
     [data-own-css] { font-family: X; background: url(https://stranger.example/a.png);
       border-image: url(https://stranger.example/b.png) 1; cursor: url(https://stranger.example/c.cur), auto;
       color: red }
     [data-own-css] a::before { content: url(https://stranger.example/d.png) }`,
  )
  await expect(page.getByText('I wait for your answer.')).toHaveCSS(
    'color',
    'rgb(255, 0, 0)',
  )
  expect(left).toEqual([])
})

test('it draws what it may, where it may, and names the rest', async ({
  page,
}) => {
  await open(page)
  const css = `[data-own-css="reply"] h2 { color: rgb(1, 2, 3); display: none; letter-spacing: 2px }
    [data-own-css="message"] { background: rgb(4, 5, 6); border-radius: 0 }
    @media (width > 1px) { h2 { color: red } }`
  await drawCss(page, css)
  const heading = page.getByRole('heading', { name: 'The plan' })
  await expect(heading).toBeVisible()
  await expect(heading).toHaveCSS('color', 'rgb(1, 2, 3)')
  await expect(heading).toHaveCSS('letter-spacing', '2px')
  await expect(page.locator('[data-own-css="message"]')).toHaveCSS(
    'background-color',
    'rgb(4, 5, 6)',
  )
  const { leftOut } = await checkCss(page, css)
  expect(leftOut).toEqual([
    'display in [data-own-css="reply"] h2: can\'t be set here',
    expect.stringMatching(/^@media.*: can't be used here$/),
  ])
  // Off again: nothing of it is left.
  await drawCss(page, '')
  await expect(heading).not.toHaveCSS('color', 'rgb(1, 2, 3)')
})

test('what one would type works, though the console sets the same', async ({
  page,
}) => {
  await open(page)
  await drawCss(
    page,
    `[data-own-css="reply"] { font-family: Georgia; font-size: 18px; color: rgb(1, 2, 3) }
     h2 { color: rgb(10, 11, 12) }
     strong { color: rgb(16, 17, 18); font-weight: normal }
     [data-own-css="reply"] li { color: rgb(4, 5, 6) }
     [data-own-css="reply"] p { color: rgb(1, 2, 3) }
     [data-own-css="reply"] a { color: rgb(7, 8, 9) !important }
     [data-own-css="reply"] a { color: red }
     [data-own-css="reply"] h2::before, [data-own-css="reply"] a[href*=",("]::after {
       text-decoration: underline; letter-spacing: 3px }
     p { letter-spacing: 1px }
     [data-own-css="message"] { border: 1px solid var(--color-accent); font-family: Söhne }`,
  )
  const words = page.getByText('I wait for your answer.')
  await expect(words).toHaveCSS('font-family', 'Georgia')
  await expect(words).toHaveCSS('font-size', '18px')
  await expect(words).toHaveCSS('color', 'rgb(1, 2, 3)')
  const heading = page.getByRole('heading', { name: 'The plan' })
  await expect(heading).toHaveCSS('font-family', 'Georgia')
  // A rule for a part wins over the one for the whole, however short it is.
  await expect(heading).toHaveCSS('color', 'rgb(10, 11, 12)')
  await expect(heading).not.toHaveCSS('font-size', '18px')
  await expect(page.getByRole('listitem').first()).toHaveCSS(
    'color',
    'rgb(4, 5, 6)',
  )
  await expect(page.getByRole('link', { name: 'the notes' })).toHaveCSS(
    'color',
    'rgb(7, 8, 9)',
  )
  await expect(words).toHaveCSS('letter-spacing', '1px')
  expect(
    await heading.evaluate(
      (one) => getComputedStyle(one, '::before').letterSpacing,
    ),
  ).toBe('3px')
  const bold = page.getByText('for good')
  await expect(bold).toHaveCSS('color', 'rgb(16, 17, 18)')
  await expect(bold).toHaveCSS('font-weight', '400')
  // Code keeps its own letters and colour.
  await expect(page.getByText('/tmp/scratch').first()).not.toHaveCSS(
    'color',
    'rgb(1, 2, 3)',
  )
  await expect(page.getByText('/tmp/scratch').first()).not.toHaveCSS(
    'font-family',
    'Georgia',
  )
  const bubble = page.locator('[data-own-css="message"]')
  await expect(bubble).toHaveCSS('border-top-width', '1px')
  await expect(bubble).not.toHaveCSS('border-top-color', 'rgb(0, 0, 0)')
  // The colour alone reaches everything that has none of its own.
  await drawCss(page, '[data-own-css="reply"] { color: rgb(1, 2, 3) }')
  for (const part of [words, heading, bold]) {
    await expect(part).toHaveCSS('color', 'rgb(1, 2, 3)')
  }
})
