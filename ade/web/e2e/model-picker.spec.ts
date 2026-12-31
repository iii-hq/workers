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

/** The look a test draws; without one it is the one that is chosen. */
let look: 'classic' | 'iii' | 't3' | '' = ''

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
  await page.goto(`${ADE}/${query || '?'}${look && `&look=${look}`}`)
}

const TRIGGER = '[data-model-picker-trigger]'
const SHEET = '[role="dialog"]'
const BOX = '[data-slot="popover-content"]'
const SEARCH = 'Search models...'

async function openPicker(page: Page, query = '') {
  await openPage(page, query)
  await page.locator(TRIGGER).click()
  await expect(page.getByPlaceholder(SEARCH)).toBeVisible()
  // Or a test would prove nothing of the look it is for.
  if (look)
    await expect(page.locator('[data-model-picker-content]')).toHaveAttribute(
      'data-picker-look',
      look,
    )
}

/** On a phone Classic is a sheet from below, the others stay a window. */
const holderOf = (page: Page) =>
  look === 'classic' && (page.viewportSize()?.width ?? 0) < 768 ? SHEET : BOX

async function boxOf(page: Page, selector = holderOf(page)) {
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
/** Turns an option on, or takes one of its two values. */
async function take(page: Page, option: string, name: string) {
  const side = page
    .getByRole('radiogroup', { name: option })
    .getByRole('radio', { name, exact: true })
  if (look === 'classic' && name === 'On') {
    const more = page.locator('details', { hasText: 'More options' })
    if ((await more.getAttribute('open')) === null)
      await more.locator('summary').click()
    return page.getByRole('switch', { name: option }).click()
  }
  if (look !== 't3') return side.click()
  if (name === 'On') return page.getByRole('button', { name: option }).click()
  await page.getByRole('button', { name: `${option}: ` }).click()
  await page.getByRole('menuitemradio', { name }).click()
}
const level = (page: Page, name: string) =>
  look === 'classic'
    ? page.getByRole('button', {
        name: `${name} reasoning effort`,
        exact: true,
      })
    : page.locator(`[data-effort-level="${name}"]`)
/** Looks a model up first where a list starts with a few. */
async function pick(page: Page, slug: string, name: string) {
  if (look === 'classic') await page.getByPlaceholder(SEARCH).fill(name)
  await option(page, slug).click()
}
const allRow = (page: Page, count: number) =>
  page.getByRole('option', {
    name: new RegExp(`^All (${count} models|models ?${count})$`),
  })
const shot = (page: Page, name: string) =>
  process.env.PICKER_SHOTS
    ? page.screenshot({
        path: `${process.env.PICKER_SHOTS}/${look}-${name}.png`,
      })
    : undefined

test.beforeEach(({ page }) =>
  page.setViewportSize({ width: 1180, height: 760 }),
)

/** Where the line's parts start and end, on the page; null for one not drawn. */
const lineOf = (page: Page) =>
  page.locator('[data-picker-line]').evaluate((svg) =>
    [...svg.children].map((child) => {
      const path = child as SVGPathElement
      if (path.hasAttribute('data-off')) return null
      const box = svg.getBoundingClientRect()
      const at = (length: number) => {
        const { x, y } = path.getPointAtLength(length)
        return { x: box.x + x, y: box.y + y }
      }
      return { from: at(0), to: at(path.getTotalLength()) }
    }),
  )
const middleOf = async (page: Page, selector: string) => {
  const box = await boxOf(page, selector)
  return { ...box, y: box.y + box.height / 2 }
}

for (const drawn of ['classic', 'iii', 't3'] as const) {
  test.describe(`in the look ${drawn}`, () => {
    test.beforeEach(() => {
      look = drawn
    })
    test.afterEach(() => {
      look = ''
    })

    test('the popup keeps its box on every tab and in a search', async ({
      page,
    }) => {
      await openPicker(page)
      const box = await boxOf(page)
      await shot(page, 'iii')
      for (const name of [
        'Codex',
        'Grok',
        // Classic has no tab for them: they lead the list of their harness.
        ...(look === 'classic'
          ? []
          : [look === 't3' ? 'Favorites' : 'Starred']),
        'iii',
      ]) {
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
      if (look === 'classic') {
        await expect(page.getByRole('slider')).toBeFocused()
        await page.keyboard.press('ArrowRight')
      } else {
        await expect(level(page, 'Medium')).toBeFocused()
        await page.keyboard.press('ArrowDown')
        await page.keyboard.press('Enter')
      }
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
      if (look !== 'classic')
        await expect(option(page, 'codex::sol')).toBeVisible()
      await shot(page, 'opens-on-favorites')
      await page.keyboard.press('Enter')
      await expect(page.locator(TRIGGER)).toHaveAttribute(
        'aria-label',
        /Acme model 1,/,
      )
    })

    test('Ultracode and the context window are a click away', async ({
      page,
    }) => {
      await openPicker(page)
      await tab(page, 'Claude Code').click()
      await option(page, 'claude::opus').click()
      const box = await boxOf(page)
      await take(page, 'Ultracode', 'On')
      await level(page, 'Max').click()
      await take(page, 'Context window', '1M')
      await shot(page, 'claude')
      // Classic grows for the options one asks for.
      if (look !== 'classic') expect(await boxOf(page)).toEqual(box)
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
      // Of 24 the newest that is no older model.
      await expect(page.locator(TRIGGER)).toHaveAttribute(
        'aria-label',
        /Acme model 20,/,
      )
      await allRow(page, 24).click()
      await page.getByPlaceholder(SEARCH).focus()
      for (let i = 0; i < 17; i += 1) await page.keyboard.press('ArrowDown')
      await expect(page.locator('[data-highlighted]')).toBeInViewport({
        ratio: 1,
      })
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
        const list = await page
          .locator('[data-model-picker-content]')
          .boundingBox()
        expect(list?.height).toBeLessThanOrEqual(box.height)
        expect(list?.width).toBeGreaterThan(box.width - 4)
        // Every row can be reached: the list scrolls to its last one.
        await page.getByPlaceholder(SEARCH).focus()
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
      const list = await page
        .locator('[data-model-picker-content]')
        .boundingBox()
      const levels = await page
        .locator('[data-model-picker-effort]')
        .boundingBox()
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
        await pick(page, 'acme::model-3', 'acme model 3')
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
        for (const name of ['Low', 'Extra High']) {
          await level(page, name).click()
          expect(await boxOf(page), name).toEqual(box)
        }
        await (look === 'classic'
          ? page.getByRole('switch', { name: 'Fast' })
          : page.getByRole('radio', { name: 'Fast', exact: true })
        ).click()
        expect(await boxOf(page)).toEqual(box)
        // The label did change its size, or this would prove nothing.
        expect((await page.locator(TRIGGER).boundingBox())?.width).not.toBe(
          label?.width,
        )
      })
    }

    test('the popup stays beside a button that gets narrower', async ({
      page,
    }) => {
      await openPicker(page, '?at=wide')
      const gap = async () => {
        const box = await boxOf(page)
        const button = await page.locator(TRIGGER).boundingBox()
        if (!button) throw new Error('no button')
        // Never -0, which is not 0 to `toBe`.
        return Math.round(button.x + button.width - box.x - box.width) || 0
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

    test('opened on words, its first match is in sight, also with the own model far down', async ({
      page,
    }) => {
      await openPage(page, '?at=right&ask=model&model=cobalt::model-3')
      await expect(page.locator('[data-highlighted]')).toBeInViewport({
        ratio: 1,
      })
      await expect(page.locator('[data-highlighted]')).not.toHaveAttribute(
        'data-model-option',
        'cobalt::model-3',
      )
    })

    test('eight levels fit without scrolling, with a note under the last', async ({
      page,
    }) => {
      const levels = 'Default,Low,Medium,High,Extra,Max,Ultra,Persistent'
      await openPicker(page, `?at=right&levels=${levels}`)
      const column = page.locator('[data-model-picker-effort]')
      const note = column.getByText('Can use a lot of your limit')
      for (const name of levels.split(','))
        await expect(level(page, name)).toBeInViewport({ ratio: 1 })
      if (look !== 'classic') await expect(note).toBeInViewport({ ratio: 1 })
      expect(
        await column.evaluate((root) =>
          [root, ...root.querySelectorAll('*')]
            .filter((one) => getComputedStyle(one).overflowY === 'auto')
            .map((one) => one.scrollHeight - one.clientHeight),
        ),
      ).toEqual([0])
      await level(page, 'Persistent').click()
      await expect(page.locator(TRIGGER)).toContainText('Persistent')
      await expect(note).toBeInViewport({ ratio: 1 })
      await shot(page, 'eight-levels-note')
    })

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
      await pick(page, 'acme::model-2', 'acme model 2')
      await expect(level(page, 'Medium')).toBeVisible()
    })
  })
}

test.describe('the line', () => {
  test.beforeEach(() => {
    look = 'iii'
  })
  test.afterEach(() => {
    look = ''
  })

  test('one line runs through what is set, a dotted one to what is looked at', async ({
    page,
  }) => {
    await openPicker(page)
    await tab(page, 'Claude Code').click()
    // Only looked at: nothing is set there yet.
    await boxOf(page)
    const harness = '[data-model-picker-provider="claude-code"]'
    const opus = '[data-model-option="claude::opus"]'
    let [model, level, look] = await lineOf(page)
    expect([model, level]).toEqual([null, null])
    expect(look?.from.y).toBeCloseTo((await middleOf(page, harness)).y, 0)
    expect(look?.to.y).toBeCloseTo((await middleOf(page, opus)).y, 0)
    await expect(page.locator('[data-effort-of]')).toHaveText('of Acme model 1')

    await option(page, 'claude::opus').click()
    await page.locator('[data-effort-level="Max"]').click()
    await page.mouse.move(0, 0)
    await expect(async () => {
      await boxOf(page)
      ;[model, level, look] = await lineOf(page)
      expect(look).toBeNull()
      expect(model?.from.y).toBeCloseTo((await middleOf(page, harness)).y, 0)
      expect(model?.to.y).toBeCloseTo((await middleOf(page, opus)).y, 0)
      expect(level?.to.y).toBeCloseTo(
        (await middleOf(page, '[data-effort-level="Max"]')).y,
        0,
      )
    }).toPass({ timeout: 5_000 })
  })

  test('in a search the dotted line leads to the row that is marked', async ({
    page,
  }) => {
    await openPicker(page, '?many=112')
    for (const [text, slug] of [
      ['model 5', 'acme::model-5'],
      ['model 50', 'acme::model-50'],
      ['opus', 'claude::opus'],
    ]) {
      await page.getByPlaceholder(SEARCH).fill(text)
      await expect(option(page, slug)).toHaveAttribute('data-highlighted', '')
      await expect(async () => {
        const row = await middleOf(page, `[data-model-option="${slug}"]`)
        expect((await lineOf(page))[2]?.to.y).toBeCloseTo(row.y, 0)
      }).toPass({ timeout: 5_000 })
    }
  })

  test('the line ends where the chosen model went out of sight, and leads back', async ({
    page,
  }) => {
    await openPicker(page, '?many=112')
    await page.getByRole('option', { name: 'All 112 models' }).click()
    const list = page.locator('[data-model-picker-list]')
    const back = page.getByRole('button', { name: 'Show the chosen model' })
    await expect(back).toBeHidden()
    await list.evaluate((one) => one.scrollTo(0, 2_000))
    await expect(back).toBeVisible()
    const box = await boxOf(page, '[data-model-picker-list]')
    const [model, level] = await lineOf(page)
    expect(Math.abs((model?.to.y ?? 0) - box.y)).toBeLessThan(6)
    expect(level).not.toBeNull()
    await back.click()
    await expect(option(page, 'acme::model-1')).toBeInViewport({ ratio: 1 })
    await expect(back).toBeHidden()
  })

  test('on a phone the line goes on from the model to the level, and no key caps', async ({
    page,
  }) => {
    await page.setViewportSize({ width: 390, height: 844 })
    await openPicker(page)
    await boxOf(page)
    await expect(page.locator(`${BOX} [data-slot="kbd"]:visible`)).toHaveCount(
      0,
    )
    const [, level] = await lineOf(page)
    const chosen = await middleOf(page, '[data-line-model="set"]')
    const medium = await middleOf(page, '[data-effort-level="Medium"]')
    expect(level?.from.y).toBeCloseTo(chosen.y, 0)
    expect(level?.from.x).toBeGreaterThan(chosen.x + 40)
    expect(level?.to.y).toBeCloseTo(medium.y, 0)
  })
})

test.describe('Classic', () => {
  test.beforeEach(() => {
    look = 'classic'
  })
  test.afterEach(() => {
    look = ''
  })
  const starred = (page: Page) =>
    page
      .locator('[data-model-option]:has([data-model-star="on"])')
      .evaluateAll((rows) =>
        rows.map((row) => (row as HTMLElement).dataset.modelOption),
      )
  const three = ['acme::model-1', 'borealis::model-9', 'cobalt::model-3']
  async function starThree(page: Page) {
    await openPicker(page, '?at=right')
    for (const slug of three) {
      await page
        .getByPlaceholder(SEARCH)
        .fill(slug.replace('::model-', ' model '))
      await option(page, slug).hover()
      await option(page, slug).locator('[data-model-star]').click()
    }
    await page.getByPlaceholder(SEARCH).fill('')
    await expect.poll(() => starred(page)).toEqual(three)
  }

  test('is as small as its rows', async ({ page }) => {
    await openPicker(page, '?at=right')
    const { width, height } = await boxOf(page)
    expect([width, height]).toEqual([444, 486])
  })

  test('has every star in the order the person drags it to', async ({
    page,
  }) => {
    await starThree(page)
    const grip = option(page, three[0]).getByRole('button', { name: /^Move/ })
    const box = await grip.boundingBox()
    if (!box) throw new Error('no grip')
    const [x, y] = [box.x + box.width / 2, box.y + box.height / 2]
    await page.mouse.move(x, y)
    await page.mouse.down()
    await page.mouse.move(x, y + 90, { steps: 6 })
    await page.mouse.up()
    await expect
      .poll(() => starred(page))
      .toEqual([three[1], three[2], three[0]])
    // The model stays the one it was: a drag picks nothing.
    await expect(page.locator(TRIGGER)).toHaveAttribute(
      'aria-label',
      /Acme model 1,/i,
    )
    // By keyboard alone: Tab leads from the search to the first grip.
    await page.getByPlaceholder(SEARCH).focus()
    await page.keyboard.press('Tab')
    await expect(
      page.getByRole('button', { name: /^Move/ }).first(),
    ).toBeFocused()
    await page.keyboard.press('End')
    await expect
      .poll(() => starred(page))
      .toEqual([three[2], three[0], three[1]])
    await expect(
      page.getByRole('button', { name: /^Move/ }).last(),
    ).toBeFocused()
  })

  test('keeps the effort and its last line in a short window', async ({
    page,
  }) => {
    for (const height of [420, 300]) {
      await page.setViewportSize({ width: 1180, height })
      await openPicker(page, '?at=right')
      await expect(page.getByPlaceholder(SEARCH)).toBeInViewport({ ratio: 1 })
      await expect(
        page.getByRole('button', { name: 'Manage models' }),
      ).toBeInViewport({ ratio: 1 })
      // Seen at once where there is room, else after scrolling to it.
      const fast = page.getByRole('switch', { name: 'Fast' })
      if (height < 400) await fast.scrollIntoViewIfNeeded()
      await expect(fast).toBeInViewport({ ratio: 1 })
      const last = await boxOf(page, '[data-model-details-trigger]')
      const { y, height: tall } = await boxOf(page, '[role="switch"]')
      expect(y + tall, `${height} px`).toBeLessThanOrEqual(last.y)
    }
  })

  test('shows the way to all models also with the own one far down', async ({
    page,
  }) => {
    // Five starred ones, and the chat on a sixth.
    await page.addInitScript(() =>
      localStorage.setItem(
        'iii-chat-favorite-models',
        JSON.stringify(
          [1, 2, 3, 4, 5].map((n) => ({
            id: `acme::model-${n}`,
            effort: 'default',
            harness: 'iii',
          })),
        ),
      ),
    )
    await openPage(page, '?at=right&model=cobalt::model-2')
    await page.locator(TRIGGER).click()
    await expect(option(page, 'cobalt::model-2')).toBeInViewport({ ratio: 1 })
    await expect(allRow(page, 26)).toBeInViewport({ ratio: 1 })
  })

  test('is a sheet on a phone, every model under its provider', async ({
    page,
  }) => {
    await page.setViewportSize({ width: 390, height: 844 })
    await openPicker(page, '?at=right')
    const sheet = page.locator(SHEET)
    const box = await boxOf(page)
    expect(box.height).toBeGreaterThan(600)
    await expect(sheet.getByRole('heading', { name: 'Model' })).toBeVisible()
    const headings = sheet.locator('[data-provider-group]')
    await expect(headings.first()).toContainText('Acme')
    // Its first model stands right under it, and none of another one between.
    await page.getByPlaceholder(SEARCH).focus()
    await page.keyboard.press('ArrowUp')
    await expect(option(page, 'cobalt::model-3')).toBeInViewport({ ratio: 1 })
    await expect(headings.last()).toContainText('Cobalt')
    await option(page, 'cobalt::model-1').click()
    expect(await boxOf(page)).toEqual(box)
    await level(page, 'High').click()
    await page.getByRole('button', { name: 'Close model picker' }).click()
    await expect(sheet).toHaveCount(0)
    await expect(page.locator(TRIGGER)).toHaveAttribute(
      'aria-label',
      /Cobalt model 1, High/i,
    )
    await expect(page.locator(TRIGGER)).toBeFocused()
  })

  test('its sheet can be used whole on a phone that lies on its side, and a small tablet', async ({
    page,
  }) => {
    for (const [width, height] of [
      [740, 360],
      [700, 900],
    ]) {
      await page.setViewportSize({ width, height })
      await openPicker(page, '?at=right')
      const box = await boxOf(page)
      const last = page.locator('[data-model-details-trigger]')
      await last.scrollIntoViewIfNeeded()
      await expect(last).toBeInViewport({ ratio: 1 })
      const foot = await boxOf(page, '[data-model-details-trigger]')
      // At the foot of the sheet, with no gap under it.
      expect(foot.y + foot.height).toBeLessThanOrEqual(box.y + box.height)
      expect(foot.y + foot.height).toBeGreaterThan(box.y + box.height - 40)
      await page.getByRole('switch', { name: 'Fast' }).click()
      await expect(page.locator(TRIGGER)).toHaveAttribute('aria-label', /Fast/)
    }
  })

  test('keeps what was typed when another style draws it in another frame', async ({
    page,
  }) => {
    look = ''
    await page.setViewportSize({ width: 390, height: 844 })
    await openPicker(page, '?at=right')
    await page.getByPlaceholder(SEARCH).fill('cobalt')
    const choice = page.getByRole('group', { name: 'Style of this picker' })
    await choice.getByText('T3 Code').click()
    await expect(page.locator(BOX)).toBeVisible()
    await expect(page.getByPlaceholder(SEARCH)).toHaveValue('cobalt')
    await choice.getByText('Classic').click()
    await expect(page.getByPlaceholder(SEARCH)).toHaveValue('cobalt')
    await expect(page.locator(BOX)).toHaveCount(0)
  })

  test('shortens a long name before anything beside it goes out of sight', async ({
    page,
  }) => {
    for (const width of [390, 1180]) {
      await page.setViewportSize({ width, height: 844 })
      await openPicker(page, '?at=right&long')
      const row = option(page, 'acme::model-1')
      const box = await row.boundingBox()
      const tick = await row.locator('svg').last().boundingBox()
      if (!box || !tick) throw new Error('no row')
      expect(tick.x + tick.width, `${width} px`).toBeLessThanOrEqual(
        box.x + box.width,
      )
      expect(
        await row.evaluate((one) => one.scrollWidth <= one.clientWidth),
        `${width} px`,
      ).toBe(true)
    }
  })

  test('manages models in a dialog over it, and is there again after it', async ({
    page,
  }) => {
    await starThree(page)
    await page.getByRole('button', { name: 'Manage models' }).click()
    const dialog = page.getByRole('dialog', { name: 'Models' })
    await expect(dialog).toBeVisible()
    await expect(dialog.locator('[data-model-slot] button')).toHaveCount(3)
    // Its list goes by the wheel, though the page behind the picker is held.
    const list = dialog.locator('ol').locator('..')
    await dialog.getByRole('button', { name: 'Star: Acme model 9' }).hover()
    await page.mouse.wheel(0, 300)
    await expect
      .poll(() => list.evaluate((one) => one.scrollTop))
      .toBeGreaterThan(0)
    // The first Escape clears the search, the picker and the dialog stay.
    await dialog.getByLabel('Search models').fill('cobalt')
    await page.keyboard.press('Escape')
    await expect(dialog.getByLabel('Search models')).toHaveValue('')
    await dialog.getByRole('button', { name: 'Star: Cobalt model 1' }).click()
    await expect(dialog.locator('[data-model-slot] button')).toHaveCount(4)
    await dialog
      .getByRole('button', { name: 'Star: Cobalt model 2' })
      .dragTo(dialog.locator('[data-model-slot="0"]'))
    await expect(dialog.locator('[data-model-slot="0"]')).toContainText(
      /Cobalt model 2/i,
    )
    await page.keyboard.press('Escape')
    await expect(dialog).toHaveCount(0)
    await expect
      .poll(() => starred(page))
      .toEqual(['cobalt::model-2', ...three, 'cobalt::model-1'])
  })
})

test('the look changes at once, with what one looked at and typed', async ({
  page,
}) => {
  await openPicker(page)
  // Nobody chose one yet.
  await expect(
    page.locator('[data-picker-look="classic"]').first(),
  ).toBeVisible()
  await tab(page, 'Claude Code').click()
  await option(page, 'claude::opus').click()
  await page.getByPlaceholder(SEARCH).fill('sonnet')
  const choice = page.getByRole('group', { name: 'Style of this picker' })
  await choice.getByText('T3 Code').click()
  await expect(page.locator('[data-picker-look="t3"]').first()).toBeVisible()
  await expect(page.locator('[data-picker-line]')).toHaveCount(0)
  await expect(page.getByPlaceholder(SEARCH)).toHaveValue('sonnet')
  await expect(option(page, 'claude::sonnet')).toBeVisible()
  // The next one opens with it, also on another visit.
  await page.reload()
  await page.locator(TRIGGER).click()
  await expect(page.locator('[data-picker-look="t3"]').first()).toBeVisible()
  await choice.getByText('Line', { exact: true }).click()
  await expect(page.locator('[data-picker-line]')).toHaveCount(1)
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

/** Waits until the page is drawn anew and nothing in it moves any more. */
const drawn = (page: Page) =>
  page.evaluate(async () => {
    // One change can set off the next: a button that shrinks makes room.
    for (let still = 0; still < 2; ) {
      await new Promise(requestAnimationFrame)
      const moving = document
        .getAnimations()
        .filter((one) => one.playState === 'running')
      still = moving.length > 0 ? 0 : still + 1
    }
  })

/** Makes the window that wide, and waits until the page is drawn that way. */
async function narrowWindowTo(page: Page, width: number) {
  await page.setViewportSize({ width, height: 700 })
  await page.waitForFunction((px) => window.innerWidth === px, width)
  await drawn(page)
}

/** Makes the pane that wide, and waits until the row is drawn that way. */
async function narrowTo(page: Page, width: number) {
  await page.evaluate(
    (px) => document.body.style.setProperty('--pane', `${px}px`),
    width,
  )
  await drawn(page)
}

for (const [name, query] of [
  ['a level that goes', '&effort=medium'],
  ['a level that stays', '&effort=persistent'],
  ['that level and Fast', '&effort=persistent&fast'],
  ['a model that is gone', '&effort=medium&model=openai::gpt-gone'],
  ['both', '&effort=persistent&model=openai::gpt-gone'],
  ['asked every time', '&effort=medium&manual'],
]) {
  test(`in a narrow pane the model's logo stays, and nothing lies over anything: ${name}`, async ({
    page,
  }) => {
    // With all of these buttons "Manual" leaves the model less room than "Auto".
    const manual = query.includes('manual')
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
        if (manual && width < 300) continue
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
          const mode = row.querySelector(
            '[data-fold="permissions"] [data-slot="select-label"]',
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
            // Whether the agent asks is said in a word at any width.
            mode:
              mode !== null &&
              box(mode).width > 0 &&
              mode.scrollWidth <= mode.clientWidth,
          }
        })
        const stays = query.includes('persistent')
        const wide = width > (stays ? 596 : 500)
        expect.soft(seen, `${width} px in a window of ${viewport} px`).toEqual({
          logo: wide ? 'harness' : 'model',
          name: wide || (!stays && width >= (manual ? 340 : 330)),
          enough: true,
          // A level that goes is cut down to nothing before the name is.
          level: stays
            ? // Under that a letter of it may still show.
              width >= 280 || expect.any(Boolean)
            : width > 500 && width < 540
              ? expect.any(Boolean)
              : wide,
          fast: query === '&effort=persistent&fast' && width > 340,
          inside: true,
          apart: true,
          inRow: true,
          mode: true,
        })
      }
    }
    if (query.includes('persistent') || manual) return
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
