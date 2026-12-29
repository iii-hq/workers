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

for (const [name, height, query] of [
  ['above its button', 900, '?at=right'],
  ['with no room above it', 900, '?at=top'],
  ['in a short window', 420, '?at=right'],
] as const) {
  test(`the console's picker is whole and keeps its box: ${name}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1280, height })
    await openPicker(page, query)
    const box = await boxOf(page)
    await shot(page, `console-${name.replaceAll(' ', '-')}`)
    expect(box.y).toBeGreaterThanOrEqual(0)
    expect(box.y + box.height).toBeLessThanOrEqual(height)
    for (const text of ['model', 'cobalt model 2', 'nothing here', '']) {
      await page.getByPlaceholder(SEARCH).fill(text)
      expect(await boxOf(page), text).toEqual(box)
    }
    // A model whose effort is fixed has a column too.
    await option(page, 'acme::model-3').click()
    expect((await boxOf(page)).width).toEqual(box.width)
    expect((await boxOf(page)).x).toEqual(box.x)
  })
}

for (const at of ['left', 'right']) {
  test(`a longer label does not move the popup: button on the ${at}`, async ({
    page,
  }) => {
    await openPicker(page, `?at=${at}`)
    const label = await page.locator(TRIGGER).boundingBox()
    const box = await boxOf(page)
    for (const level of ['Low', 'Extra High']) {
      await page.locator(`[data-effort-level="${level}"]`).click()
      expect(await boxOf(page), level).toEqual(box)
    }
    await page.getByRole('radio', { name: 'Fast' }).click()
    expect(await boxOf(page)).toEqual(box)
    // The label did change its size, or this would prove nothing.
    expect((await page.locator(TRIGGER).boundingBox())?.width).not.toBe(
      label?.width,
    )
  })
}

test('the popup stays beside a button that gets narrower', async ({ page }) => {
  await openPicker(page, '?at=wide')
  const gap = async () => {
    const box = await boxOf(page)
    const button = await page.locator(TRIGGER).boundingBox()
    if (!button) throw new Error('no button')
    return Math.round(button.x + button.width - box.x - box.width)
  }
  expect(await gap()).toBe(0)
  for (const margin of ['400px', '0px']) {
    await page.locator('main').evaluate((main, right) => {
      main.style.marginRight = right
    }, margin)
    await expect.poll(gap).toBe(0)
  }
})

test('opened on some words it marks the first match, and Enter takes it', async ({
  page,
}) => {
  await openPage(page, '?at=right&ask=cobalt%20model%202')
  await expect(page.getByPlaceholder(SEARCH)).toHaveValue('cobalt model 2')
  await expect(page.getByPlaceholder(SEARCH)).toBeFocused()
  await expect(option(page, 'cobalt::model-2')).toHaveAttribute(
    'data-highlighted',
    '',
  )
  await page.keyboard.press('Enter')
  await expect(page.locator(TRIGGER)).toHaveAttribute(
    'aria-label',
    /Cobalt model 2,/i,
  )
})

test('eight levels fit without scrolling, with a note under the last', async ({
  page,
}) => {
  const levels = 'Default,Low,Medium,High,Extra,Max,Ultra,Persistent'
  await openPicker(page, `?at=right&levels=${levels}`)
  const column = page.locator('[data-model-picker-effort]')
  await expect(column.locator('[data-effort-level]')).toHaveCount(8)
  await expect(column.getByText('Can use a lot of your limit')).toBeInViewport({
    ratio: 1,
  })
  expect(
    await column.evaluate((root) =>
      [root, ...root.querySelectorAll('*')]
        .filter((one) => getComputedStyle(one).overflowY === 'auto')
        .map((one) => one.scrollHeight - one.clientHeight),
    ),
  ).toEqual([0])
  await column.locator('[data-effort-level="Persistent"]').click()
  await expect(page.locator(TRIGGER)).toContainText('Persistent')
  await shot(page, 'eight-levels-note')
})

for (const agent of ['', '&agent']) {
  test(`the phone's button says the model beside a level that stays${agent && ', and the agent'}`, async ({
    page,
  }) => {
    const levels = 'Default,Low,Persistent'
    await openPage(page, `?at=bar&effort=persistent&levels=${levels}${agent}`)
    for (const width of [430, 414, 390, 375, 360, 352, 340, 320]) {
      await narrowWindowTo(page, width)
      const seen = await page.locator(TRIGGER).evaluate((button) => {
        const shown = (el: Element | null | undefined) =>
          (el?.getClientRects().length ?? 0) > 0
        const name = button.querySelector('[data-model-picker-name]')
        const logo = button.querySelector('[data-model-picker-name-logo] > *')
        const level = button.querySelector('[data-composer-control-label]')
        const row = button.closest('.composer-mobile-toolbar')
        const edge = button.getBoundingClientRect().right
        return {
          either: shown(name) !== shown(logo),
          // About eight letters, or the whole name.
          enough:
            !shown(name) ||
            (name?.clientWidth ?? 0) >= Math.min(name?.scrollWidth ?? 0, 48),
          level: shown(level),
          inside: (level?.getBoundingClientRect().right ?? 0) <= edge,
          row: (row?.scrollWidth ?? 1) <= (row?.clientWidth ?? 0),
        }
      })
      expect(seen, `${width} px`).toEqual({
        either: true,
        enough: true,
        level: true,
        inside: true,
        row: true,
      })
    }
  })
}

/** Waits two frames: the first may still draw what was there before. */
const twoFrames = (page: Page) =>
  page.evaluate(async () => {
    for (let frame = 0; frame < 2; frame += 1)
      await new Promise(requestAnimationFrame)
  })

/** Makes the window that wide, and waits until the page is drawn that way. */
async function narrowWindowTo(page: Page, width: number) {
  await page.setViewportSize({ width, height: 700 })
  await page.waitForFunction((px) => window.innerWidth === px, width)
  await twoFrames(page)
}

/** Makes the pane that wide, and waits until the row is drawn that way. */
async function narrowTo(page: Page, width: number) {
  await page.evaluate(
    (px) => document.body.style.setProperty('--pane', `${px}px`),
    width,
  )
  await twoFrames(page)
}

for (const [name, query] of [
  ['a level that goes', '&effort=medium'],
  ['a level that stays', '&effort=persistent'],
  ['that level and Fast', '&effort=persistent&fast'],
  ['a model that is gone', '&effort=medium&model=openai::gpt-gone'],
  ['both', '&effort=persistent&model=openai::gpt-gone'],
]) {
  test(`in a narrow pane the model's logo stays, and nothing lies over anything: ${name}`, async ({
    page,
  }) => {
    await openPage(page, `?at=row&levels=Low,Medium,Persistent${query}`)
    // The pane gets narrow, not the window: under 640 px that would be a phone,
    // under 768 px some buttons already are a phone's. The row folds by its
    // width without the 20 px at its sides.
    for (const [viewport, widths] of [
      [
        1280,
        [
          720, 661, 660, 596, 595, 540, 501, 500, 460, 437, 436, 420, 405, 404,
          388, 361, 360, 341, 340, 330, 300, 280, 270, 268,
        ],
      ],
      [700, [660, 500, 436, 405, 404, 340, 300, 268]],
    ] as const) {
      await narrowWindowTo(page, viewport)
      for (const width of widths) {
        await narrowTo(page, width)
        const seen = await page.locator(TRIGGER).evaluate((trigger) => {
          const row = trigger.closest('.composer-desktop-toolbar') as Element
          const box = (el: Element) => el.getBoundingClientRect()
          const edge = box(trigger)
          const line = box(trigger.querySelector(':scope > span') ?? trigger)
          const buttons = [...row.querySelectorAll('button')]
            .map(box)
            .filter((one) => one.width > 0)
          // What the button draws; a name without room is on a line below it.
          const drawn = (selector: string) =>
            [...trigger.querySelectorAll(selector)].filter(
              (el) => box(el).width > 0 && box(el).top < edge.bottom,
            )
          const harness = drawn('[data-model-picker-trigger-icon] *')
          const model = drawn('[data-model-picker-name-logo] *')
          const name = drawn('[data-model-picker-name]')
          const level = drawn('[data-composer-control-label]')
          const all = [
            ...harness,
            ...model,
            ...name,
            ...level,
            ...drawn('[data-composer-control-icon]'),
            ...drawn('[data-model-picker-unavailable]'),
          ]
          return {
            logo: model.length > 0 ? 'model' : harness.length > 0 && 'harness',
            name: name.length > 0,
            // Some letters of the name, or none of it.
            enough: name.every(
              (el) => box(el).width >= Math.min(el.scrollWidth, 30),
            ),
            level: level.length > 0,
            fast: drawn('[data-composer-control-icon]').length > 0,
            inside: all.every(
              (el) =>
                box(el).left >= Math.max(line.left, edge.left) - 0.5 &&
                box(el).right <= Math.min(line.right, edge.right) + 0.5,
            ),
            apart: buttons.every(
              (one, i) => i === 0 || one.left >= buttons[i - 1].right - 0.5,
            ),
            inRow: buttons.every(
              (one) => one.left >= box(row).left && one.right <= box(row).right,
            ),
          }
        })
        const stays = query.includes('persistent')
        const wide = width > (stays ? 596 : 500)
        expect.soft(seen, `${width} px in a window of ${viewport} px`).toEqual({
          logo: wide ? 'harness' : 'model',
          name: wide || (!stays && width >= 330),
          enough: true,
          // A level that goes is cut down to nothing before the name is.
          level: stays
            ? width >= 280
            : width > 500 && width < 540
              ? expect.any(Boolean)
              : wide,
          fast: query === '&effort=persistent&fast' && width > 340,
          inside: true,
          apart: true,
          inRow: true,
        })
      }
    }
    if (query.includes('persistent')) return
    // A short name needs less room than the first letters of a long one.
    await narrowTo(page, 300)
    expect(
      await page.locator('[data-model-picker-name]').evaluate((el) => {
        el.textContent = 'o3'
        const button = el.closest('button')?.getBoundingClientRect()
        const { right, bottom } = el.getBoundingClientRect()
        return button && right <= button.right && bottom <= button.bottom
      }),
    ).toBe(true)
  })
}

const SHEET = '[role="dialog"]'

test('the phone sheet keeps its box, and adding a provider comes back', async ({
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await openPage(page, '?at=sheet')
  await page.getByRole('button', { name: /Acme model 1/i }).click()
  await expect(page.getByPlaceholder(SEARCH)).toBeVisible()
  const box = await boxOf(page, SHEET)
  await shot(page, 'phone-sheet')
  for (const text of ['cobalt model 3', 'nothing here', '']) {
    await page.getByPlaceholder(SEARCH).fill(text)
    expect(await boxOf(page, SHEET), text).toEqual(box)
  }
  // The list takes what the levels and the last line leave, down to the
  // sheet's foot.
  const footOf = async (selector: string) => {
    const { y, height } = await boxOf(page, selector)
    return y + height
  }
  const last = '[data-model-details-trigger]'
  const foot = await footOf(last)
  expect(foot).toBeLessThanOrEqual(box.y + box.height)
  expect(foot).toBeGreaterThan(box.y + box.height - 40)
  expect(await footOf('[data-model-picker-effort]')).toBeLessThanOrEqual(
    (await boxOf(page, last)).y,
  )
  await option(page, 'acme::model-2').click()
  await expect(page.locator('[data-effort-level="Medium"]')).toBeVisible()
})
