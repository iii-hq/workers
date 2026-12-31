/// <reference lib="dom" />

import { fileURLToPath, URL } from 'node:url'
import { expect, type Page, test } from '@playwright/test'
import tailwindcss from '@tailwindcss/vite'
import react from '@vitejs/plugin-react'
import { build, type Rollup } from 'vite'

// Real messages and a real approval over real pictures, in a real browser, no
// engine: only a browser draws a file again and keeps it.
const ADE = 'http://ade.test'
const web = (path: string) =>
  fileURLToPath(new URL(`../${path}`, import.meta.url))

test.describe.configure({ mode: 'default' })
test.use({
  channel: process.env.CONSOLE_E2E_BROWSER_CHANNEL,
  video: 'off',
  viewport: { width: 900, height: 700 },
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
      rollupOptions: { input: web('e2e/chat-picture.fixture.tsx') },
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

async function open(page: Page): Promise<void> {
  await page.route('**/*', (route) => {
    const url = new URL(route.request().url())
    const body = url.origin === ADE ? files.get(url.pathname) : undefined
    if (body === undefined) return route.abort()
    return route.fulfill({
      contentType: TYPES[url.pathname.split('.').pop() ?? ''] ?? 'text/html',
      body: typeof body === 'string' ? body : Buffer.from(body),
    })
  })
  await page.goto(`${ADE}/`)
  await page.waitForFunction(() => 'choose' in window)
  await expect(page.getByRole('button', { name: 'Approve' })).toBeVisible()
  await page.evaluate(() => document.fonts.ready)
}

type Kept = { type: string; bytes: string }
interface Fixture {
  choose(file: File): Promise<Kept | string | null>
  remove(): Promise<void>
  darker(): void
}

/** Chooses a picture painted in these colours, side by side. The file carries
 *  a note behind its last byte, as a camera leaves one in a photo. */
const choose = (page: Page, colors: string[], type = 'image/png') =>
  page.evaluate(
    async ([paint, mime]) => {
      const canvas = document.createElement('canvas')
      canvas.width = 640
      canvas.height = 400
      const context = canvas.getContext('2d') as CanvasRenderingContext2D
      paint.forEach((color, index) => {
        context.fillStyle = color
        const wide = canvas.width / paint.length
        context.fillRect(index * wide, 0, wide, canvas.height)
      })
      const blob = await new Promise<Blob>((done) =>
        canvas.toBlob((made) => done(made as Blob), 'image/png'),
      )
      const file = new File([blob, 'Taken at 47.37 N, 8.54 E'], 'a.png', {
        type: mime,
      })
      return (window as unknown as Fixture).choose(file)
    },
    [colors, type] as const,
  )

const chosen = (page: Page) => page.locator('html[data-chat-picture]')

/** The colour drawn at a point of the page. */
async function pixel(page: Page, x: number, y: number): Promise<number[]> {
  const shot = await page.screenshot({
    clip: { x, y, width: 1, height: 1 },
  })
  return page.evaluate(async (data) => {
    const blob = await (await fetch(`data:image/png;base64,${data}`)).blob()
    const bitmap = await createImageBitmap(blob)
    const canvas = new OffscreenCanvas(1, 1)
    const context = canvas.getContext('2d') as OffscreenCanvasRenderingContext2D
    context.drawImage(bitmap, 0, 0)
    return Array.from(context.getImageData(0, 0, 1, 1).data.slice(0, 3))
  }, shot.toString('base64'))
}

for (const mode of ['light', 'dark']) {
  test(`an approval looks the same over every picture, ${mode}`, async ({
    page,
  }) => {
    await open(page)
    if (mode === 'dark') {
      await page.evaluate(() => (window as unknown as Fixture).darker())
    }
    const card = page.getByTestId('f1').locator('.function-call-surface')
    const inside = async () => {
      // Without its round corners: there the picture shows, as it should.
      const box = await card.boundingBox()
      if (!box) throw new Error('no card')
      return page.screenshot({
        clip: {
          x: box.x + 12,
          y: box.y + 1,
          width: box.width - 24,
          height: box.height - 2,
        },
      })
    }
    await choose(page, ['#000000'])
    await expect(chosen(page)).toHaveCount(1)
    const first = await inside()
    const ground = await pixel(page, 5, 5)
    for (const colors of [['#ffffff'], ['#ff0000', '#00ff00', '#0000ff']]) {
      await choose(page, colors)
      // The picture itself is another one.
      await expect.poll(() => pixel(page, 5, 5)).not.toEqual(ground)
      expect((await inside()).equals(first), colors.join()).toBe(true)
    }
  })
}

test('it is kept without the note, comes back and goes for good', async ({
  page,
}) => {
  await open(page)
  const bare = await pixel(page, 5, 5)
  const kept = (await choose(page, ['#204080'])) as Kept
  expect(kept.type).toBe('image/jpeg')
  expect(kept.bytes).not.toContain('Taken at')
  await expect(chosen(page)).toHaveCount(1)
  expect(await pixel(page, 5, 5)).not.toEqual(bare)

  await page.reload()
  await expect(chosen(page)).toHaveCount(1)

  await page.evaluate(() => (window as unknown as Fixture).remove())
  await expect(chosen(page)).toHaveCount(0)
  expect(await pixel(page, 5, 5)).toEqual(bare)
})

test('what is no picture says so and changes nothing', async ({ page }) => {
  await open(page)
  expect(await choose(page, ['#204080'], 'image/svg+xml')).toBe(
    'Only JPEG, PNG and WebP pictures work here.',
  )
  const broken = await page.evaluate(() =>
    (window as unknown as Fixture).choose(
      new File(['<svg onload="x()"/>'], 'a.png', { type: 'image/png' }),
    ),
  )
  expect(broken).toBe("This picture can't be read.")
  await expect(chosen(page)).toHaveCount(0)
})
