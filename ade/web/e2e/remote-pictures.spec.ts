/// <reference lib="dom" />

import { fileURLToPath, URL } from 'node:url'
import { expect, type Page, test } from '@playwright/test'
import tailwindcss from '@tailwindcss/vite'
import react from '@vitejs/plugin-react'
import { build, type Rollup } from 'vite'

// The real Markdown component in a real browser, no engine: only a browser
// says what a reply makes it fetch. Every request to another origin is
// counted here and answered by this file, so nothing leaves the machine.
const ADE = 'http://ade.test'
const STRANGER = 'https://stranger.example'
const PNG = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==',
  'base64',
)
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
      rollupOptions: { input: web('e2e/remote-pictures.fixture.tsx') },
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

const TYPES: Record<string, string> = {
  js: 'text/javascript',
  css: 'text/css',
  svg: 'image/svg+xml',
}

/** Opens the page; the list grows with each request that leaves the ADE. */
async function open(page: Page): Promise<string[]> {
  const left: string[] = []
  await page.route('**/*', async (route) => {
    const url = new URL(route.request().url())
    if (url.origin !== ADE) {
      left.push(url.href)
      return route.fulfill({ contentType: 'image/png', body: PNG })
    }
    const body = files.get(url.pathname)
    if (body === undefined) return route.fulfill({ status: 404 })
    return route.fulfill({
      contentType: TYPES[url.pathname.split('.').pop() ?? ''] ?? 'text/html',
      body: typeof body === 'string' ? body : Buffer.from(body),
    })
  })
  await page.goto(`${ADE}/`)
  await page.waitForFunction(() => 'showReply' in window)
  return left
}

const show = (page: Page, reply: string) =>
  page.evaluate(
    (text) =>
      (window as unknown as { showReply(text: string): void }).showReply(text),
    reply,
  )

/** Longer than the hover card's delay and a lazy image's first look. */
const settle = (page: Page) => page.waitForTimeout(1_000)

const FORMS: Record<string, string> = {
  'an address': `![shot](${STRANGER}/a.png?d=secret)`,
  'a reference': `![shot][r]\n\n[r]: ${STRANGER}/a.png`,
  'no scheme': '![shot](//stranger.example/a.png)',
  'one slash': '![shot](https:/stranger.example/a.png)',
  'an uppercase scheme': '![shot](HTTPS://STRANGER.example/a.png)',
  'this machine, another port': '![shot](http://127.0.0.1:9/a.png)',
  'the ADE, another port': '![shot](http://ade.test:9/a.png)',
  'a link around it': `[![shot](${STRANGER}/a.png)](https://acme.example)`,
}

for (const [form, reply] of Object.entries(FORMS)) {
  test(`asks another origin once, after the tap: ${form}`, async ({ page }) => {
    const left = await open(page)
    await show(page, reply)
    await settle(page)
    expect(left).toEqual([])

    const button = page.getByRole('button', { name: 'Show picture' })
    await page.locator('[data-image-chip]').hover()
    await settle(page)
    await button.hover()
    await button.focus()
    await settle(page)
    expect(left).toEqual([])

    await page.keyboard.press('Enter')
    const picture = page.locator('img')
    await expect(picture).toHaveJSProperty('naturalWidth', 1)
    await expect(picture).toBeFocused()
    await settle(page)
    expect(left).toHaveLength(1)
    expect(page.url()).toBe(`${ADE}/`)
  })
}

// Chromium itself refuses a picture whose address carries a name, so there is
// no request to count after the tap.
test('names the host behind a name in the address', async ({ page }) => {
  const left = await open(page)
  await show(
    page,
    '![shot](https://acme:pw@stranger.example/a.png) ![shot](http://ade.test@stranger.example/a.png)',
  )
  const chips = page.locator('[data-image-chip]')
  await expect(chips).toHaveCount(2)
  for (const chip of await chips.all()) {
    await expect(chip).toHaveAccessibleName('shot, from stranger.example')
    await chip.hover()
    await settle(page)
  }
  expect(left).toEqual([])
})

test('shows a long host whole', async ({ page }) => {
  await open(page)
  await page.setViewportSize({ width: 360, height: 640 })
  const host = `${'github.com.'.repeat(12)}stranger.example`
  await show(page, `![from github.com](https://${host}/a.png)`)
  const line = page.locator('.chat-prose-image-chip__host')
  await expect(line).toHaveText(`from ${host}`)
  // Each of its letters is on the screen, with nothing over it.
  const hidden = await line.evaluate((node) => {
    const text = node.firstChild as Text
    return [...text.data].filter((letter, at) => {
      const range = document.createRange()
      range.setStart(text, at)
      range.setEnd(text, at + 1)
      const box = range.getBoundingClientRect()
      const top = document.elementFromPoint(
        box.x + box.width / 2,
        box.y + box.height / 2,
      )
      return letter !== ' ' && top !== node
    })
  })
  expect(hidden).toEqual([])
})

test('text that is not a picture asks nobody', async ({ page }) => {
  const left = await open(page)
  const markup = [
    `<img src="${STRANGER}/a.png" srcset="${STRANGER}/b.png 2x">`,
    `<picture><source srcset="${STRANGER}/a.png"></picture>`,
    `<video src="${STRANGER}/a.mp4" poster="${STRANGER}/a.png"></video>`,
    `<audio src="${STRANGER}/a.mp3"></audio>`,
    `<iframe src="${STRANGER}/"></iframe>`,
    `<link rel="stylesheet" href="${STRANGER}/a.css">`,
    `<style>@import url(${STRANGER}/a.css); body{background:url(${STRANGER}/a.png)}</style>`,
    `<p style="background:url(${STRANGER}/a.png)">x</p>`,
    `<svg><image href="${STRANGER}/a.png"/><use href="${STRANGER}/a.svg#a"/></svg>`,
  ].join('\n')
  await show(
    page,
    [
      markup,
      ...['html', 'svg', 'css'].map((l) => `\`\`\`${l}\n${markup}\n\`\`\``),
      `$$\\includegraphics{${STRANGER}/a.png}$$`,
      `[a link](${STRANGER}/a) and \`${STRANGER}/b\``,
      'done',
    ].join('\n\n'),
  )
  await expect(page.getByText('done', { exact: true })).toBeVisible()
  await settle(page)
  expect(left).toEqual([])
})

const DIAGRAMS: Record<string, string> = {
  "a node's picture": `flowchart TD\n A@{ img: "${STRANGER}/a.png", label: "x", w: 60, h: 60 }`,
  themeCSS: `%%{init: {"themeCSS": "rect{mask-image:url(${STRANGER}/a.png)} svg{background-image:url(${STRANGER}/b.png)}"}}%%\nflowchart TD\n A[x]`,
  "an actor's icon": `sequenceDiagram\n participant A\n properties A: {"icon": "${STRANGER}/a.png"}\n A->>A: x`,
  "a block's style": `block-beta\n a["x"]\n style a fill:url(${STRANGER}/a.png)`,
}

for (const [part, source] of Object.entries(DIAGRAMS)) {
  test(`a Mermaid diagram asks nobody: ${part}`, async ({ page }) => {
    const left = await open(page)
    const fence = (text: string) => `\`\`\`mermaid\n${text}\n\`\`\``
    // The one after it is drawn, so the first one is over, drawn or not.
    await show(page, `${fence(source)}\n\n${fence('flowchart LR\n A --> B')}`)
    const drawn = page.locator('[data-mermaid-diagram] img')
    await expect(drawn.last()).toHaveJSProperty('complete', true)
    await expect(page.getByText('Rendering diagram')).toHaveCount(0)
    await settle(page)
    expect(left).toEqual([])
  })
}

test('a diagram with a colour Mermaid cannot read spoils no other one', async ({
  page,
}) => {
  await open(page)
  const bad = `%%{init: {"theme": "base", "themeVariables": {"primaryColor": "brand"}}}%%\nflowchart LR\n A --> B`
  await show(
    page,
    [bad, 'flowchart LR\n C --> D']
      .map((text) => `\`\`\`mermaid\n${text}\n\`\`\``)
      .join('\n\n'),
  )
  await expect(page.getByText('Rendering diagram')).toHaveCount(0)
  await expect(page.locator('[data-mermaid-diagram] img')).toHaveCount(1)
})
