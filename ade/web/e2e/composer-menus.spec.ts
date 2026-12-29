/// <reference lib="dom" />

import { fileURLToPath, URL } from 'node:url'
import { expect, type Page, test } from '@playwright/test'
import tailwindcss from '@tailwindcss/vite'
import react from '@vitejs/plugin-react'
import { build, type Rollup } from 'vite'

// The rich composer's menus in a real browser, without an engine: only a
// browser lays rows out, cuts them off and finds room for a card beside them.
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
    resolve: {
      alias: [
        {
          find: /^@\/lib\/iii-client$/,
          replacement: web('e2e/composer-menus.client.ts'),
        },
        { find: '@', replacement: web('src') },
      ],
      dedupe: ['react', 'react-dom'],
    },
    build: {
      write: false,
      minify: false,
      rollupOptions: { input: web('e2e/composer-menus.fixture.tsx') },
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
  const page = (theme: string) =>
    `<!doctype html><html data-theme="${theme}"><head><meta name="viewport" content="width=device-width,initial-scale=1">${head}</head><body class="bg-bg text-ink font-sans"><div id="root"></div></body></html>`
  files.set('/', page('light'))
  files.set('/dark', page('dark'))
})

const TYPES: Record<string, string> = {
  js: 'text/javascript',
  css: 'text/css',
  svg: 'image/svg+xml',
}

async function open(page: Page, path = '/') {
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
  await page.goto(`${ADE}${path}`)
  await editor(page).click()
}

const editor = (page: Page) => page.locator('.composer-rich')
const menu = (page: Page) => page.locator('[data-composer-menu]')
const card = (page: Page) => page.locator('[data-composer-menu-row]')
const row = (page: Page, name: string) =>
  menu(page).getByRole('option').filter({ hasText: name }).first()
const sent = (page: Page) => page.locator('[data-sent]')
const shot = (page: Page, name: string) =>
  page.screenshot({ path: test.info().outputPath(`${name}.png`) })
const box = async (page: Page, what: ReturnType<typeof menu>) => {
  const found = await what.boundingBox()
  if (!found) throw new Error('nothing drawn')
  const size = page.viewportSize()
  expect(found.x).toBeGreaterThanOrEqual(0)
  expect(found.y).toBeGreaterThanOrEqual(0)
  expect(found.x + found.width).toBeLessThanOrEqual(size?.width ?? 0)
  expect(found.y + found.height).toBeLessThanOrEqual(size?.height ?? 0)
  return found
}

for (const path of ['/', '/dark']) {
  test(`shows a cut off row in full beside the menu (${path})`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1440, height: 800 })
    await open(page, path)
    await page.keyboard.type('/')
    await expect(row(page, 'review')).toBeVisible()
    await expect(card(page)).toHaveCount(0)
    await row(page, 'review').hover()
    await expect(card(page)).toContainText('nothing to say.')
    const [list, beside] = [
      await box(page, menu(page)),
      await box(page, card(page)),
    ]
    expect(beside.x).toBeGreaterThanOrEqual(list.x + list.width)
    await shot(page, `card${path === '/' ? '' : '-dark'}`)

    // The keys lead it on, and it is gone where a row has room for its words.
    await page.keyboard.press('ArrowDown')
    await expect(card(page)).toContainText('acme/release-notes')
    await page.keyboard.press('ArrowUp')
    await page.keyboard.press('ArrowUp')
    await expect(row(page, 'plan')).toHaveAttribute('aria-selected', 'true')
    await expect(card(page)).toHaveCount(0)
    await page.keyboard.press('ArrowDown')
    await expect(card(page)).toBeVisible()
    await page.keyboard.press('Escape')
    await expect(card(page)).toHaveCount(0)
  })
}

test('puts the card above the menu in a narrow window', async ({ page }) => {
  await page.setViewportSize({ width: 700, height: 800 })
  await open(page)
  await page.keyboard.type('/')
  await expect(row(page, 'review')).toBeVisible()
  await row(page, 'acme/release-notes').hover()
  await expect(card(page)).toContainText('nothing to say.')
  const list = await box(page, menu(page))
  const above = await box(page, card(page))
  // No row is covered, or the arrow keys would lead behind the card.
  expect(above.y + above.height).toBeLessThanOrEqual(list.y)
  // As wide as the menu can be, and nothing of the text is lost.
  expect(
    await card(page).evaluate((el) => el.scrollHeight - el.clientHeight),
  ).toBeLessThanOrEqual(0)
  await shot(page, 'card-narrow')

  await page.setViewportSize({ width: 1440, height: 800 })
  await expect
    .poll(async () => (await card(page).boundingBox())?.x ?? 0)
    .toBeGreaterThanOrEqual(list.width)
})

test.describe('on a phone', () => {
  test.use({ hasTouch: true, isMobile: true })
  test('has no card over the rows', async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 800 })
    await open(page)
    await page.keyboard.type('/')
    await expect(row(page, 'review')).toBeVisible()
    await box(page, menu(page))
    await page.keyboard.type('rev')
    await expect(row(page, 'review')).toHaveAttribute('aria-selected', 'true')
    await expect(card(page)).toBeHidden()
    await shot(page, 'phone')
  })
})

test('lists skills behind $ and leaves prices alone', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 800 })
  await open(page)
  await page.keyboard.type('It costs $5, so $')
  await expect(menu(page).getByRole('option')).toHaveCount(3)
  await shot(page, 'dollar')
  await page.keyboard.type('pla')
  await page.keyboard.press('Enter')
  await expect(menu(page)).toHaveCount(0)
  await page.keyboard.press('Enter')
  await expect(sent(page)).toHaveText('It costs $5, so /skill:plan')
})

test('puts the text of a skill into the message', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 800 })
  await open(page)
  await page.keyboard.type(':rev')
  await expect(row(page, 'review')).toHaveAttribute('aria-selected', 'true')
  await shot(page, 'colon')
  await page.keyboard.press('Enter')
  await expect(menu(page)).toContainText("Reading the skill's text")
  await page.keyboard.press('Enter')
  await expect(editor(page).locator('h1')).toHaveText('Review')
  await expect(editor(page).locator('li')).toHaveCount(2)
  await page.keyboard.type('And be kind.')
  await shot(page, 'colon-text')
  await page.keyboard.press('Enter')
  await expect(sent(page)).toHaveText(
    /^# Review.*Be `brief`\.\s+And be kind\.$/s,
  )

  // Written on meanwhile, the draft is the person's.
  await page.keyboard.type(':rev')
  await expect(row(page, 'review')).toHaveAttribute('aria-selected', 'true')
  await page.keyboard.press('Enter')
  await page.keyboard.type(' or not')
  await page.waitForTimeout(400)
  await expect(editor(page)).toHaveText(':rev or not')
})

test('finds pull requests behind #', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 800 })
  await open(page)
  await page.keyboard.type('Look at #')
  await expect(menu(page).getByRole('option')).toHaveCount(2)
  await shot(page, 'hash')
  await page.keyboard.type('login')
  await expect(menu(page).getByRole('option')).toHaveCount(3)
  await expect(row(page, 'login.ts')).toHaveAttribute('aria-selected', 'true')
  await shot(page, 'hash-words')
  await row(page, '#120').click()
  await page.keyboard.type('and #7')
  await expect(row(page, '#7')).toHaveAttribute('aria-selected', 'true')
  await page.keyboard.press('Enter')
  await page.keyboard.press('Enter')
  await expect(sent(page)).toHaveText(
    'Look at https://github.com/acme/shop/pull/120 and https://github.com/acme/shop/pull/7',
  )

  // An issue stays what was typed.
  await page.keyboard.type('fixes #12')
  await expect(row(page, '#120')).toBeVisible()
  await page.keyboard.press('Enter')
  await expect(sent(page)).toHaveText('fixes #12')
})

test('goes on past a space behind @ while a name fits', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 800 })
  await open(page)
  await page.keyboard.type('See @Opening ho', { delay: 40 })
  await expect(row(page, 'Opening hours.md')).toHaveAttribute(
    'aria-selected',
    'true',
  )
  await shot(page, 'at-space')
  await page.keyboard.press('Enter')
  await page.keyboard.press('Enter')
  await expect(sent(page)).toHaveText('See #file(docs/Opening hours.md)')

  // A sentence is none, at any speed.
  for (const delay of [0, 60]) {
    const text = `ask @anna about the trees ${delay}`
    await page.keyboard.type(text, { delay })
    await page.keyboard.press('Enter')
    await expect(sent(page)).toHaveText(text)
  }
})

test('hundreds of skills leave no gap, wherever the list is scrolled to', async ({
  page,
}) => {
  await open(page, '/?skills=300')
  await page.keyboard.type('/')
  await expect(row(page, 'many-1000')).toBeVisible()
  const options = menu(page).getByRole('option')
  expect(await options.count()).toBeLessThan(45)
  const list = menu(page).getByRole('listbox')
  /** What stands at every few pixels down the middle of the list. */
  const holes = () =>
    list.evaluate(async (box) => {
      await new Promise((done) => requestAnimationFrame(() => setTimeout(done)))
      const { left, top, height, width } = box.getBoundingClientRect()
      let empty = 0
      for (let y = 6; y < height - 6; y += 8) {
        const there = document.elementFromPoint(left + width / 2, top + y)
        if (!there?.closest('[role="option"]')) empty += 1
      }
      return empty
    })
  expect(await holes()).toBe(0)
  for (const part of [0.2, 0.5, 0.93, 0.1]) {
    await list.evaluate((box, to) => {
      box.scrollTop = box.scrollHeight * to
    }, part)
    await expect.poll(holes).toBe(0)
  }
  // The wheel moves the list under a mouse that points at a row, and stays.
  const box = await list.boundingBox()
  if (!box) throw new Error('no list')
  await page.mouse.move(box.x + 60, box.y + 40)
  await page.mouse.move(box.x + 62, box.y + 41)
  const at = () => list.evaluate((node) => Math.round(node.scrollTop))
  const from = await at()
  await page.mouse.wheel(0, 900)
  await expect.poll(at).toBe(from + 900)
  await page.waitForTimeout(300)
  expect(await at()).toBe(from + 900)
  await page.mouse.move(2, 2)
  // Every row a key goes to is in view as a whole, also far from the last one.
  const cut = () =>
    menu(page)
      .locator('[aria-selected="true"]')
      .evaluate((node) => {
        const row = node.getBoundingClientRect()
        const list = node.closest('[role="listbox"]')?.getBoundingClientRect()
        if (!list) return Number.NaN
        return Math.max(0, list.top - row.top, row.bottom - list.bottom)
      })
  for (let i = 0; i < 14; i++) {
    await page.keyboard.press('ArrowDown')
    await expect.poll(cut).toBeLessThan(1)
  }
  // Up from the first row goes to the last one, which comes into view.
  await page.keyboard.press('Escape')
  await page.keyboard.press('Backspace')
  await page.keyboard.type('/')
  await expect(row(page, 'many-1000')).toBeVisible()
  await page.keyboard.press('ArrowUp')
  const last = menu(page).locator('[aria-selected="true"]')
  await expect(last).toHaveText(/many-1299/)
  await expect(last).toBeInViewport({ ratio: 1 })
  await page.keyboard.press('Enter')
  await expect(editor(page)).toContainText('many-1299')
})
