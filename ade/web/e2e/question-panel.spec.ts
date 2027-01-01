/// <reference lib="dom" />

import { fileURLToPath, URL } from 'node:url'
import { expect, type Page, test } from '@playwright/test'
import tailwindcss from '@tailwindcss/vite'
import react from '@vitejs/plugin-react'
import { build, type Rollup } from 'vite'

// The real question panel in a real browser, no engine: only a browser says
// what of it is in sight.
const ADE = 'http://ade.test'
const web = (path: string) =>
  fileURLToPath(new URL(`../${path}`, import.meta.url))

// One build for the file: the tests share a worker.
test.describe.configure({ mode: 'default' })
test.use({ channel: process.env.CONSOLE_E2E_BROWSER_CHANNEL, video: 'off' })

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
      rollupOptions: { input: web('e2e/question-panel.fixture.tsx') },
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

async function open(page: Page, lines: number, options: number) {
  await page.route('**/*', async (route) => {
    const body = files.get(new URL(route.request().url()).pathname)
    if (body === undefined) return route.fulfill({ status: 404 })
    const type = route.request().url().split('.').pop() ?? ''
    await route.fulfill({
      contentType:
        { js: 'text/javascript', css: 'text/css' }[type] ?? 'text/html',
      body: typeof body === 'string' ? body : Buffer.from(body),
    })
  })
  await page.goto(`${ADE}/`)
  await page.waitForFunction(() => 'showQuestion' in window)
  await page.evaluate(
    ([l, o]) =>
      (
        window as unknown as { showQuestion: (l: number, o: number) => void }
      ).showQuestion(l, o),
    [lines, options],
  )
  await page.getByRole('button', { name: /^Tree 1\b/ }).waitFor()
}

/** Of each scroll area, question and answers: how much shows, what it holds,
 *  and how high its content is. */
const areas = (page: Page) =>
  page.locator('[data-slot="scroll-area-viewport"]').evaluateAll((all) =>
    all.map((area) => ({
      shown: area.clientHeight,
      holds: area.scrollHeight,
      content: (area.firstElementChild as HTMLElement).offsetHeight,
    })),
  )

for (const [name, size] of [
  ['desktop', { width: 1280, height: 860 }],
  ['phone', { width: 390, height: 700 }],
  ['a low window', { width: 900, height: 420 }],
] as const) {
  test.describe(name, () => {
    test.use({ viewport: size })

    test('a long question leaves the first answer in sight, and scrolls', async ({
      page,
    }) => {
      await open(page, 40, 2)
      await expect(
        page.getByRole('button', { name: /^Tree 1\b/ }),
      ).toBeInViewport({ ratio: 1 })
      const [question] = await areas(page)
      expect(question.holds).toBeGreaterThan(question.shown)
      expect(question.shown).toBeGreaterThan(40)
      await page.getByText('Line 40 of the question.').scrollIntoViewIfNeeded()
      await expect(page.getByText('Line 40 of the question.')).toBeInViewport()
      await expect(
        page.getByRole('button', { name: /^Tree 1\b/ }),
      ).toBeInViewport({ ratio: 1 })
    })

    test('a short question shows whole beside many answers', async ({
      page,
    }) => {
      await open(page, 1, 20)
      const [question, answers] = await areas(page)
      expect(question.holds).toBeLessThanOrEqual(question.shown + 1)
      expect(answers.holds).toBeGreaterThan(answers.shown)
      const limit = Math.min(384, size.height * 0.4)
      expect(question.shown + answers.shown).toBeLessThanOrEqual(limit + 1)
      await page.getByRole('button', { name: /^Tree 20\b/ }).click()
    })

    test('a short question with two answers takes no more than it needs', async ({
      page,
    }) => {
      await open(page, 1, 2)
      const [question] = await areas(page)
      expect(Math.abs(question.shown - question.content)).toBeLessThanOrEqual(1)
    })
  })
}

test('a longer question shows whole while there is room for it', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 860 })
  await open(page, 5, 2)
  const [question, answers] = await areas(page)
  expect(question.content).toBeGreaterThan(100)
  expect(Math.abs(question.shown - question.content)).toBeLessThanOrEqual(1)
  expect(answers.holds).toBeLessThanOrEqual(answers.shown + 1)
})
