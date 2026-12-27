/// <reference lib="dom" />

import { fileURLToPath, URL } from 'node:url'
import { expect, type Page, test } from '@playwright/test'
import tailwindcss from '@tailwindcss/vite'
import react from '@vitejs/plugin-react'
import { build, type Rollup } from 'vite'
import type { ComposerPlace } from '../src/lib/composer-place'

// "babysit this PR" in the rich composer and a real browser, without an
// engine: only a browser draws the words, pastes, and runs an input method.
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
      rollupOptions: { input: web('e2e/skill-phrases.fixture.tsx') },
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
const lit = (page: Page) => page.locator('.composer-phrase')
const card = (page: Page) => page.locator('[data-skill-phrase-card]')
const send = (page: Page) =>
  page.getByRole('button', { name: 'send message' }).click()
const sent = async (page: Page) =>
  JSON.parse((await page.locator('[data-sent]').textContent()) || 'null')
const shot = (page: Page, name: string) =>
  page.screenshot({ path: test.info().outputPath(`${name}.png`) })

test('lights up, says which skill it is, and takes it along', async ({
  page,
}) => {
  await page.setViewportSize({ width: 900, height: 480 })
  await open(page)
  await page.keyboard.type(
    'Babysit this pull request, then write release notes',
  )
  await expect(lit(page)).toHaveText(['Babysit'])
  await expect(page.locator('.composer-phrase-offer')).toHaveText(
    'release notes',
  )
  const place = await lit(page).boundingBox()
  await shot(page, '1-lit')

  await lit(page).hover()
  await expect(card(page)).toContainText('Babysit a pull request')
  // Above the words, and the caret is still in them.
  const box = await card(page).boundingBox()
  expect((box?.y ?? 0) + (box?.height ?? 999)).toBeLessThanOrEqual(
    place?.y ?? 0,
  )
  await expect(editor(page)).toBeFocused()
  await expect(
    card(page).getByRole('button', { name: 'View instructions' }),
  ).toBeVisible()
  await shot(page, '2-card')
  await page.mouse.move(5, 5)
  await expect(card(page)).toHaveCount(0)

  // The caret stands behind the offer: Tab takes it, and stays in the text.
  await page.keyboard.press('Tab')
  await expect(lit(page)).toHaveText(['Babysit', 'release notes'])
  await expect(editor(page)).toBeFocused()
  await page.keyboard.press('Enter')
  expect(await sent(page)).toMatchObject({
    text: 'Babysit this pull request, then write release notes',
    skills: ['babysit-pr', 'kit/release-notes'],
  })
})

test('Escape takes it back, and an undo brings it again', async ({ page }) => {
  await open(page)
  await page.keyboard.type('babysit')
  await page.keyboard.press('Escape')
  await expect(lit(page)).toHaveCount(0)
  await expect(editor(page)).toHaveText('babysit')
  await page.keyboard.press('ControlOrMeta+z')
  await expect(editor(page)).toHaveText('babysit')
  await expect(lit(page)).toHaveText(['babysit'])
  await page.keyboard.press('Escape')
  await page.keyboard.type(' it')
  await send(page)
  expect(await sent(page)).toEqual({ text: 'babysit it', attachments: [] })
})

test('pasted words stay dark, typed ones beside them light up', async ({
  page,
}) => {
  await open(page)
  await editor(page).evaluate((field) => {
    const clipboardData = new DataTransfer()
    clipboardData.setData('text/plain', 'Somebody wrote: babysit all of them. ')
    field.dispatchEvent(
      new ClipboardEvent('paste', {
        clipboardData,
        bubbles: true,
        cancelable: true,
      }),
    )
  })
  await expect(editor(page)).toContainText('babysit all of them')
  await expect(lit(page)).toHaveCount(0)
  await page.keyboard.type('Please babysit only this one')
  await expect(lit(page)).toHaveCount(1)
  await shot(page, '3-pasted')
})

// Prevents: dictation comes in dark like a paste, or a phrase that only the
// clean-up wrote starts a skill.
test('dictated words light up when they were said', async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 480 })
  await open(page)
  const dictate = (text: string, heard: string) =>
    page.evaluate(
      ([words, said]) =>
        (window as unknown as { holdPlace(): ComposerPlace | null })
          .holdPlace()
          ?.insert(words, { heard: said }),
      [text, heard],
    )
  expect(await dictate('Baby sit this PR. ', 'baby sit this PR')).toBe(true)
  await expect(lit(page)).toHaveText(['Baby sit'])
  expect(
    await dictate('Then babysit the build. ', 'then maybe sit with the build'),
  ).toBe(true)
  await expect(editor(page)).toContainText('Then babysit the build.')
  await expect(lit(page)).toHaveText(['Baby sit'])
  await shot(page, '5-dictated')
  await page.keyboard.type('Now go')
  await send(page)
  expect(await sent(page)).toMatchObject({
    text: 'Baby sit this PR. Then babysit the build. Now go',
    skills: ['babysit-pr'],
  })
})

// Prevents: what is written leaves the page before anybody switched it on, or
// an offer over a whole sentence covers the words or can't be taken.
test('a sentence that means a skill gets an offer, once it is on', async ({
  page,
}) => {
  const asked = () =>
    page.evaluate(() => (window as unknown as { asked: string[] }).asked)
  const offer = page.locator('.composer-phrase-offer')
  await page.setViewportSize({ width: 900, height: 480 })
  await open(page)
  await page.keyboard.type('Tell me when CI is done.')
  await page.waitForTimeout(1_500)
  expect(await asked()).toEqual([])

  await page.evaluate(() => localStorage.setItem('iii-skill-meaning', 'on'))
  await page.reload()
  await editor(page).click()
  await page.keyboard.type('Look at the login page. Tell me when CI is done.')
  await expect(offer).toHaveText('Tell me when CI is done.')
  expect(await asked()).toEqual(['Tell me when CI is done.'])
  await offer.hover()
  await expect(card(page)).toContainText('Babysit a pull request')
  // The skill has a phrase, but this sentence is none.
  await expect(card(page)).not.toContainText('your phrase')
  await expect(editor(page)).toBeFocused()
  await shot(page, '6-by-meaning')
  await page.mouse.move(5, 5)
  await expect(card(page)).toHaveCount(0)
  await page.keyboard.press('Tab')
  await expect(lit(page)).toHaveText(['Tell me when CI is done.'])
  await shot(page, '7-by-meaning-taken')
  await page.keyboard.press('Enter')
  expect(await sent(page)).toMatchObject({ skills: ['babysit-pr'] })
})

// Prevents: a phone's keyboard still writes the word, nothing is lit, and the
// skill goes along all the same.
test('a word an input method still writes counts once it is lit', async ({
  page,
}) => {
  await open(page)
  await page.keyboard.type('please ')
  const keyboard = await page.context().newCDPSession(page)
  await keyboard.send('Input.imeSetComposition', {
    text: 'babysit',
    selectionStart: 7,
    selectionEnd: 7,
  })
  await expect(editor(page)).toContainText('please babysit')
  const drawn = await lit(page).count()
  await page
    .getByRole('button', { name: 'send message' })
    .evaluate((button: HTMLElement) => button.click())
  const { skills = [] } = await sent(page)
  expect(skills).toHaveLength(drawn)

  await editor(page).click()
  await keyboard.send('Input.insertText', { text: 'babysit' })
  await expect(lit(page)).toHaveText(['babysit'])
})

test.describe('on a phone', () => {
  test.use({ viewport: { width: 390, height: 700 }, hasTouch: true })

  test('a tap opens the card inside the screen', async ({ page }) => {
    await open(page, '/dark')
    await page.keyboard.type('keep an eye on the build')
    await expect(lit(page)).toHaveText(['keep an eye on'])
    await lit(page).tap()
    await expect(card(page)).toBeVisible()
    const box = await card(page).boundingBox()
    expect(box?.x).toBeGreaterThanOrEqual(0)
    expect((box?.x ?? 0) + (box?.width ?? 999)).toBeLessThanOrEqual(390)
    await shot(page, '4-phone')
    await card(page).getByRole('button', { name: 'Not this time' }).tap()
    await expect(lit(page)).toHaveCount(0)
    await expect(card(page)).toHaveCount(0)
  })
})

// Prevents: "/goal babysit this PR" goes out without the skill, or words light
// up that no agent gets.
test('lights up in a command only when the agent gets its words', async ({
  page,
}) => {
  await page.setViewportSize({ width: 900, height: 480 })
  await open(page)
  await page.keyboard.type('/standup babysit this pull request')
  await expect(editor(page)).toHaveText('/standup babysit this pull request')
  await expect(lit(page)).toHaveCount(0)
  await shot(page, '8-in-a-workers-command')

  await page.keyboard.press('ControlOrMeta+a')
  await page.keyboard.type('/goal babysit this pull request until it is merged')
  await expect(lit(page)).toHaveText(['babysit'])
  await shot(page, '9-in-a-goal')
  await page.keyboard.press('Enter')
  expect(await sent(page)).toMatchObject({
    text: '/goal babysit this pull request until it is merged',
    skills: ['babysit-pr'],
  })
})
