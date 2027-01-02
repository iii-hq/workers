/// <reference lib="dom" />

import { fileURLToPath, URL } from 'node:url'
import { expect, type Page, test } from '@playwright/test'
import tailwindcss from '@tailwindcss/vite'
import react from '@vitejs/plugin-react'
import { build, type Rollup } from 'vite'

// Broadcast mode in a real browser, no engine: only pixels say whether a
// detail can be read, so two pages that differ in the detail alone must look
// the same.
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
      rollupOptions: { input: web('e2e/broadcast-mode.fixture.tsx') },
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

declare global {
  interface Window {
    broadcast(on: boolean): void
    words(text: string): void
    show(text: string): void
    shadow(html: string): void
  }
}

async function open(page: Page): Promise<void> {
  await page.route('**/*', async (route) => {
    const url = new URL(route.request().url())
    const body = url.origin === ADE ? files.get(url.pathname) : undefined
    if (body === undefined) return route.fulfill({ status: 404 })
    return route.fulfill({
      contentType: TYPES[url.pathname.split('.').pop() ?? ''] ?? 'text/html',
      body: typeof body === 'string' ? body : Buffer.from(body),
    })
  })
  await page.goto(`${ADE}/`)
  await page.waitForFunction(() => 'show' in window)
}

const show = async (page: Page, text: string) => {
  await page.evaluate((value) => window.show(value), text)
  await expect(page.getByTestId('field')).toHaveValue(text)
}
const broadcast = (page: Page, on: boolean) =>
  page.evaluate((value) => window.broadcast(value), on)
const look = async (page: Page, id: string) =>
  (
    await page
      .getByTestId(id)
      .screenshot({ animations: 'disabled', caret: 'hide' })
  ).toString('base64')

/** The browser draws an edge up to 2 of 255 lighter or darker from one time to
 *  the next. A letter that shows through is far above 4. */
const NOISE = 4

/** How far the two pictures, or two lists of them, are apart at most. */
const apart = (page: Page, one: string | string[], other: string | string[]) =>
  page.evaluate(
    async (pairs) => {
      const pixels = async (picture: string) => {
        const image = new Image()
        image.src = `data:image/png;base64,${picture}`
        await image.decode()
        const { width, height } = image
        const context = new OffscreenCanvas(width, height).getContext('2d')
        if (!context) throw new Error('no canvas')
        context.drawImage(image, 0, 0)
        return context.getImageData(0, 0, width, height)
      }
      let most = 0
      for (const pair of pairs) {
        const [a, b] = await Promise.all(pair.map(pixels))
        if (a.width !== b.width || a.height !== b.height) return 255
        for (const [at, value] of a.data.entries())
          most = Math.max(most, Math.abs(value - b.data[at]))
      }
      return most
    },
    [one].flat().map((picture, index) => [picture, [other].flat()[index]]),
  )
type Looks = [one: string | string[], other: string | string[]]
const expectAlike = async (page: Page, ...looks: Looks) =>
  expect(await apart(page, ...looks)).toBeLessThanOrEqual(NOISE)
const expectDifferent = async (page: Page, ...looks: Looks) =>
  expect(await apart(page, ...looks)).toBeGreaterThan(NOISE)

/** Pairs of the same width in a monospace font: only what is hidden differs. */
const PAIRS: [what: string, one: string, other: string][] = [
  ['an email', 'ana@example.com', 'bob@company.net'],
  ['an IPv4 address', '192.168.0.17', '203.115.9.84'],
  ['an IPv6 address', 'fd7a:115c:a1e0::17', '2001:db8f:9c42::83'],
  ['a key', 'sk-ant-api03-AAAABBBBCCCC', 'sk-pro-key77-ZZZZYYYYXXXX'],
  [
    'a signed token',
    'eyJhbGciOiJI.eyJzdWIi.abcdef',
    'eyJ0eXAiOiJK.eyJpc3Mi.uvwxyz',
  ],
  ['a password', 'password=hunter22', 'password=correct9'],
  ['an amount', '$1,204.50', '$9,873.61'],
]

for (const [what, one, other] of PAIRS) {
  test(`${what} can't be read in a reply, code, a field or a drawing`, async ({
    page,
  }) => {
    await open(page)
    const looks = async (value: string) => {
      const seen: string[] = []
      for (const text of [`\`${value}\``, `\`\`\`sh\nx ${value} y\n\`\`\``]) {
        await show(page, text)
        seen.push(await look(page, 'reply'))
      }
      await show(page, value)
      for (const id of ['field', 'drawing', 'choice', 'hint'])
        seen.push(await look(page, id))
      return seen
    }
    // Without broadcast mode each of them differs, so each comparison can fail.
    const plain = [await looks(one), await looks(other)]
    for (const [index, seen] of plain[0].entries())
      await expectDifferent(page, seen, plain[1][index])
    await broadcast(page, true)
    await expectAlike(page, await looks(one), await looks(other))
    await show(page, one)
    await expect(page.getByTestId('field')).toHaveAttribute(
      'data-broadcast-mask',
    )
    await expect(page.getByTestId('field')).toHaveAttribute('title', '')
    // The page itself is as it was: copied and sent text stays the same.
    await expect(page.getByTestId('field')).toHaveValue(one)
    await expect(page.getByTestId('reply')).toContainText(one)
    await broadcast(page, false)
    await expect(page.getByTestId('field')).toHaveAttribute('title', one)
    await expectDifferent(page, await looks(one), await looks(other))
  })
}

test('text that has nothing to hide looks the same', async ({ page }) => {
  await open(page)
  await show(page, 'Run `pnpm test` at 12:30, then read chapter 4.2.')
  const before = await look(page, 'reply')
  await broadcast(page, true)
  await expectAlike(page, await look(page, 'reply'), before)
})

test('the words a person adds are hidden, in any case', async ({ page }) => {
  await open(page)
  await page.evaluate(() => window.words('acme\nab\n'))
  await broadcast(page, true)
  await show(page, '`for ACME today`')
  const one = await look(page, 'reply')
  await page.evaluate(() => window.words('zeta'))
  await show(page, '`for Zeta today`')
  // Words count once somebody stops typing them.
  await expect
    .poll(async () => apart(page, await look(page, 'reply'), one))
    .toBeLessThanOrEqual(NOISE)
  // Two letters would hide half of every page, so that line does nothing.
  await page.evaluate(() => window.words('ab'))
  await broadcast(page, false)
  await show(page, '`Zeta is about tabs`')
  const plain = await look(page, 'reply')
  // Turned on, it takes the newest words at once.
  await broadcast(page, true)
  await expectAlike(page, await look(page, 'reply'), plain)
})

test('a covered detail stays covered under the pointer', async ({ page }) => {
  await open(page)
  await show(page, 'Hello')
  const detail = page.getByTestId('detail').locator('[data-private]')
  await detail.hover()
  await expect(detail).toHaveText(/ana\.lopez@example\.com/)
  await broadcast(page, true)
  await expect(detail).not.toContainText('ana.lopez@example.com')
  // It says it is disabled, so Playwright would wait.
  await detail.click({ force: true })
  await expect(detail).not.toContainText('ana.lopez@example.com')
})

test('pictures and terminals are hidden, whatever is in them', async ({
  page,
}) => {
  await open(page)
  await show(page, 'Hello')
  const draw = (color: string) =>
    page.getByTestId('picture').evaluate((node, fill) => {
      const context = (node as HTMLCanvasElement).getContext('2d')
      if (!context) throw new Error('no canvas')
      context.fillStyle = fill
      context.fillRect(0, 0, 40, 40)
    }, color)
  await draw('red')
  const red = await look(page, 'picture')
  await draw('blue')
  await expectDifferent(page, await look(page, 'picture'), red)
  await broadcast(page, true)
  const hidden = await look(page, 'picture')
  await draw('red')
  await expectAlike(page, await look(page, 'picture'), hidden)
  await expect(page.getByTestId('terminal')).toHaveCSS('opacity', '0')
  // It still takes keys: hiding the field they go to would drop the focus.
  const keys = page.getByLabel('terminal keys')
  await keys.focus()
  await page.keyboard.type('ls')
  await expect(keys).toHaveValue('ls')
})

test('a page in a shadow root is covered as it changes', async ({ page }) => {
  await open(page)
  await show(page, 'Hello')
  await page.evaluate(() => window.shadow('<p>Nothing here</p>'))
  await broadcast(page, true)
  const looks = async (html: string) => {
    await page.evaluate((value) => window.shadow(value), html)
    return look(page, 'shadow')
  }
  // Two inline elements make one address.
  const line = (name: string) =>
    `<p style="font-family: monospace"><b>${name}@</b><i>example.com</i></p>`
  await expectAlike(page, await looks(line('ana')), await looks(line('bob')))
  // Two neighbours with a gap are two details, not one long number.
  const row = (address: string) =>
    `<div style="display: flex; gap: 1em; font-family: monospace"><span>${address}</span><span>49134</span></div>`
  await expectAlike(
    page,
    await looks(row('192.0.2.17')),
    await looks(row('198.5.7.42')),
  )
})

test('a selection doesn’t uncover it, and a link doesn’t say it', async ({
  page,
}) => {
  await open(page)
  const looks = async (value: string) => {
    await show(page, `Write to ${value} or see \`${value}\``)
    await page.getByTestId('reply').click({ position: { x: 1, y: 1 } })
    await page.evaluate(() => {
      const reply = document.querySelector('[data-testid="reply"]')
      if (reply) getSelection()?.selectAllChildren(reply)
    })
    return look(page, 'reply')
  }
  await page.addStyleTag({
    content: '[data-testid="reply"] * { font-family: monospace !important }',
  })
  await expectDifferent(
    page,
    await looks('ana@example.com'),
    await looks('bob@company.net'),
  )
  await broadcast(page, true)
  await expectAlike(
    page,
    await looks('ana@example.com'),
    await looks('bob@company.net'),
  )
  const link = page.getByTestId('reply').locator('a')
  await expect(link).toHaveAttribute('href', 'about:blank')
  await broadcast(page, false)
  await expect(link).toHaveAttribute('href', 'mailto:bob@company.net')
})

test('a word in a detail leaves nothing of the detail', async ({ page }) => {
  await open(page)
  await page.evaluate(() => window.words('ana\nbob'))
  await broadcast(page, true)
  await show(page, '`ana@example.com`')
  const one = await look(page, 'reply')
  await show(page, '`bob@company.net`')
  await expectAlike(page, await look(page, 'reply'), one)
})

test('a shadow root made while it is on is covered too', async ({ page }) => {
  await open(page)
  await show(page, 'Hello')
  await broadcast(page, true)
  const looks = async (name: string) => {
    await page.evaluate(
      (value) =>
        window.shadow(`<p style="font-family: monospace">${value}</p>`),
      `${name}@example.com`,
    )
    return look(page, 'shadow')
  }
  await expectAlike(page, await looks('ana'), await looks('bob'))
})

test('a reload keeps it on, from the first frame', async ({ page }) => {
  await open(page)
  await broadcast(page, true)
  await page.reload()
  await page.waitForFunction(() => 'show' in window)
  await expect(page.locator('html')).toHaveAttribute('data-broadcast', '')
  await show(page, '`ana@example.com`')
  const one = await look(page, 'reply')
  await show(page, '`bob@company.net`')
  await expectAlike(page, await look(page, 'reply'), one)
})

test('a password stays hidden when its field starts to show it', async ({
  page,
}) => {
  await open(page)
  const looks = async (value: string) => {
    await show(page, value)
    await page
      .getByTestId('secret')
      .evaluate((field: HTMLInputElement) => (field.type = 'text'))
    return look(page, 'secret')
  }
  await expectDifferent(page, await looks('hunter22'), await looks('correct9'))
  await broadcast(page, true)
  await expectAlike(page, await looks('hunter22'), await looks('correct9'))
})

test('a field that says it holds a secret is covered while it shows it', async ({
  page,
}) => {
  await open(page)
  const looks = async (value: string) => {
    await show(page, value)
    return look(page, 'shown-secret')
  }
  await expectDifferent(page, await looks('hunter22'), await looks('correct9'))
  await broadcast(page, true)
  await expectAlike(page, await looks('hunter22'), await looks('correct9'))
})

test('a shadow root that replaces its style sheets is covered again', async ({
  page,
}) => {
  await open(page)
  await show(page, 'Hello')
  await broadcast(page, true)
  const looks = async (name: string) => {
    await page.evaluate((value) => {
      window.shadow('<input style="font-family: monospace">')
      const root = document.querySelector('[data-testid="shadow"]')?.shadowRoot
      if (!root) return
      root.adoptedStyleSheets = [new CSSStyleSheet()]
      const field = root.querySelector('input')
      if (field) field.value = value
      root.append(document.createElement('p'))
    }, `${name}@example.com`)
    return look(page, 'shadow')
  }
  await expectAlike(page, await looks('ana'), await looks('bob'))
})

test('a link whose address is taken still opens', async ({ page }) => {
  await open(page)
  await page.evaluate(() => window.words('acme'))
  await show(page, '[the pull request](https://github.test/acme/app/pull/7)')
  await broadcast(page, true)
  const link = page.getByTestId('reply').locator('a')
  await expect(link).toHaveAttribute('href', 'about:blank')
  const opened: string[] = []
  await page.exposeFunction('opened', (href: string) => opened.push(href))
  // On the window, after the page's own handlers: what the browser would open.
  await page.evaluate(() =>
    window.addEventListener('click', (event) => {
      event.preventDefault()
      const href = (event.target as Element).closest('a')?.getAttribute('href')
      ;(window as unknown as { opened(href: string): void }).opened(href ?? '')
    }),
  )
  await link.click()
  await expect(link).toHaveAttribute('href', 'about:blank')
  await link.focus()
  await page.keyboard.press('Enter')
  await expect.poll(() => opened.length).toBeGreaterThan(1)
  // Taken away again, so the key press is through: one opening too many would
  // be there by now.
  await expect(link).toHaveAttribute('href', 'about:blank')
  expect(opened).toEqual(Array(2).fill('https://github.test/acme/app/pull/7'))
  await broadcast(page, false)
  await expect(link).toHaveAttribute(
    'href',
    'https://github.test/acme/app/pull/7',
  )
})

test('what the page takes away meanwhile stays away', async ({ page }) => {
  await open(page)
  await show(page, '[write to her](mailto:ana@example.com)')
  await broadcast(page, true)
  const link = page.getByTestId('reply').locator('a')
  await expect(link).toHaveAttribute('href', 'about:blank')
  await link.evaluate((node) => {
    node.setAttribute('title', 'ana@example.com')
    node.removeAttribute('href')
  })
  await expect(link).toHaveAttribute('title', '')
  await link.click()
  await expect(link).not.toHaveAttribute('href')
  // Emptied by the page, though it was empty already.
  await link.evaluate((node) => node.setAttribute('title', ''))
  await page.evaluate(() => new Promise(requestAnimationFrame))
  await broadcast(page, false)
  await expect(link).toHaveAttribute('title', '')
  await expect(link).not.toHaveAttribute('href')
  // Both ways once more: nothing is left of the first time.
  await link.evaluate((node) => node.setAttribute('title', 'ana@example.com'))
  await broadcast(page, true)
  await expect(link).toHaveAttribute('title', '')
  await broadcast(page, false)
  await expect(link).toHaveAttribute('title', 'ana@example.com')
})

test('a link whose title and address change together still opens and comes back', async ({
  page,
}) => {
  await open(page)
  await show(page, '[write to her](mailto:ana@example.com)')
  await broadcast(page, true)
  const link = page.getByTestId('reply').locator('a')
  await expect(link).toHaveAttribute('href', 'about:blank')
  await link.evaluate((node) => {
    node.setAttribute('title', 'bob@example.com')
    node.setAttribute('href', 'mailto:bob@example.com')
  })
  await expect(link).toHaveAttribute('title', '')
  await expect(link).toHaveAttribute('href', 'about:blank')
  const opened: string[] = []
  await page.exposeFunction('opened', (href: string) => opened.push(href))
  await page.evaluate(() =>
    window.addEventListener('click', (event) => {
      event.preventDefault()
      const href = (event.target as Element).closest('a')?.getAttribute('href')
      ;(window as unknown as { opened(href: string): void }).opened(href ?? '')
    }),
  )
  await link.click()
  await expect.poll(() => opened).toEqual(['mailto:bob@example.com'])
  await expect(link).toHaveAttribute('href', 'about:blank')
  await broadcast(page, false)
  await expect(link).toHaveAttribute('title', 'bob@example.com')
  await expect(link).toHaveAttribute('href', 'mailto:bob@example.com')
})

test('a link the page empties and clicks at once doesn’t open what it had', async ({
  page,
}) => {
  await open(page)
  await show(page, '[write to her](mailto:ana@example.com)')
  await broadcast(page, true)
  const link = page.getByTestId('reply').locator('a')
  await expect(link).toHaveAttribute('href', 'about:blank')
  const opened = await link.evaluate((node) => {
    let href: string | null = null
    window.addEventListener('click', (event) => {
      event.preventDefault()
      href = node.getAttribute('href')
    })
    node.removeAttribute('href')
    node.setAttribute('href', 'about:blank')
    ;(node as HTMLElement).click()
    return href
  })
  expect(opened).toBe('about:blank')
  await broadcast(page, false)
  await expect(link).toHaveAttribute('href', 'about:blank')
})

test('a link the page empties while it opens stays empty', async ({ page }) => {
  await open(page)
  await show(page, '[write to her](mailto:ana@example.com)')
  await broadcast(page, true)
  const link = page.getByTestId('reply').locator('a')
  await expect(link).toHaveAttribute('href', 'about:blank')
  await link.evaluate((node) =>
    node.addEventListener('click', (event) => {
      event.preventDefault()
      node.setAttribute('href', 'about:blank')
    }),
  )
  await link.click()
  // Past the moment in which its address was back.
  await page.evaluate(() => new Promise((done) => setTimeout(done, 50)))
  await broadcast(page, false)
  await expect(link).toHaveAttribute('href', 'about:blank')
})

test('a word that is in the cover itself doesn’t stop the page', async ({
  page,
}) => {
  await open(page)
  await page.evaluate(() => window.words('blank'))
  await show(page, '[the blank form](https://example.test/blank)')
  await broadcast(page, true)
  const link = page.getByTestId('reply').locator('a')
  await expect(link).toHaveAttribute('href', 'about:blank')
  await broadcast(page, false)
  await expect(link).toHaveAttribute('href', 'https://example.test/blank')
})

test('what has left the page gets back what is its own', async ({ page }) => {
  await open(page)
  await show(page, '[write to her](mailto:ana@example.com)')
  await broadcast(page, true)
  const link = page.getByTestId('reply').locator('a')
  await expect(link).toHaveAttribute('href', 'about:blank')
  const seen = await link.evaluate(async (node) => {
    const parent = node.parentNode as Node
    parent.removeChild(node)
    await new Promise(requestAnimationFrame)
    const away = node.getAttribute('href')
    node.setAttribute('href', 'https://example.test/open')
    parent.appendChild(node)
    await new Promise(requestAnimationFrame)
    return [away, node.getAttribute('href')]
  })
  expect(seen).toEqual(['mailto:ana@example.com', 'https://example.test/open'])
  await broadcast(page, false)
  await expect(link).toHaveAttribute('href', 'https://example.test/open')
})

test('a drawing with an address in two parts is covered', async ({ page }) => {
  await open(page)
  await show(page, 'nothing')
  await page.getByTestId('reply').evaluate((node) => {
    node.innerHTML =
      '<svg width="300" height="30"><text y="20">ana@<tspan>example.com</tspan></text></svg>'
  })
  await broadcast(page, true)
  await expect(page.getByTestId('reply').locator('tspan')).toHaveAttribute(
    'data-broadcast-highlight',
  )
})

test('a field is covered in the frame its detail arrives', async ({ page }) => {
  await open(page)
  await show(page, 'nothing')
  await broadcast(page, true)
  const colours = await page.getByTestId('hint').evaluate(async (field) => {
    const input = field as HTMLInputElement
    input.style.transition = 'color 2s, background-color 2s'
    input.value = 'ana@example.com'
    input.dispatchEvent(new Event('input', { bubbles: true }))
    await new Promise(requestAnimationFrame)
    const style = getComputedStyle(input)
    return [style.color, style.webkitTextFillColor]
  })
  expect(colours).toEqual(['rgba(0, 0, 0, 0)', 'rgba(0, 0, 0, 0)'])
})

test('what is copied from a covered field is what is in it', async ({
  page,
}) => {
  // A browser with a window would write to the clipboard of the person here.
  test.skip(Boolean(process.env.CONSOLE_E2E_BROWSER_CHANNEL))
  await open(page)
  await show(page, 'ana@example.com')
  await broadcast(page, true)
  await page.getByTestId('field').focus()
  await page.keyboard.press('ControlOrMeta+a')
  await page.keyboard.press('ControlOrMeta+c')
  await page.getByTestId('hint').focus()
  await page.keyboard.press('ControlOrMeta+v')
  await expect(page.getByTestId('hint')).toHaveValue('ana@example.com')
})
