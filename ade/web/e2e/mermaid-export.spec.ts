/// <reference lib="dom" />

import { expect, test } from '@playwright/test'
import { buildPage, open, show } from './markdown-page'

// The picture as the chat shows it and as it is saved: one SVG file that has
// to hold the whole drawing and its colours.
test.describe.configure({ mode: 'default' })
// Optional local override when Playwright's bundled Chromium is not installed.
test.use({ channel: process.env.CONSOLE_E2E_BROWSER_CHANNEL, video: 'off' })

test.beforeAll(async () => {
  test.setTimeout(240_000)
  await buildPage()
})

const DIAGRAMS = {
  flowchart: `flowchart TD
    A[ObserverRegistry] -->|a long label on an edge| B{日本語のラベル}
    B --> C[Function + hooks]
    B --> D([BindingLifecycle 👩‍💻])
    subgraph S[A group with a title of its own]
      D --> D
    end`,
  sequence: `sequenceDiagram
    participant A as A participant with a long name
    A->>A: a message to itself, longer than the box
    Note right of A: a note at the right-hand edge
    A->>B: $$x^2$$`,
  class: `classDiagram
    class Registry { +register(id, handler) Promise~void~ }
    Registry "1" o-- "*" Observer : holds`,
}

for (const theme of ['light', 'dark']) {
  for (const [type, source] of Object.entries(DIAGRAMS)) {
    test(`the picture holds the entire ${type} in ${theme} theme`, async ({
      page,
    }) => {
      await open(page)
      // The page's own CSS must not change how the drawing is measured.
      await page.addStyleTag({
        content: 'svg text { font-size: 80px !important; }',
      })
      await page.evaluate((theme) => {
        document.documentElement.dataset.theme = theme
      }, theme)
      await show(page, `\`\`\`mermaid\n${source}\n\`\`\``)
      const picture = page.getByAltText('Mermaid diagram')
      await expect(picture).not.toHaveJSProperty('naturalWidth', 0)
      const drawn = await picture.evaluate(async (image: HTMLImageElement) => {
        const canvas = document.createElement('canvas')
        canvas.width = image.naturalWidth
        canvas.height = image.naturalHeight
        const ctx = canvas.getContext('2d')
        if (!ctx) throw new Error('Canvas unavailable')
        ctx.drawImage(image, 0, 0)
        const { data } = ctx.getImageData(0, 0, canvas.width, canvas.height)
        let [left, top, right, bottom] = [canvas.width, canvas.height, 0, 0]
        let darkest = 255
        let lightest = 0
        for (let i = 0; i < data.length; i += 4) {
          if (data[i + 3] === 0) continue
          const x = (i / 4) % canvas.width
          const y = Math.floor(i / 4 / canvas.width)
          left = Math.min(left, x)
          top = Math.min(top, y)
          right = Math.max(right, x)
          bottom = Math.max(bottom, y)
          if (data[i + 3] < 255) continue
          darkest = Math.min(darkest, data[i])
          lightest = Math.max(lightest, data[i])
        }
        const root = new DOMParser().parseFromString(
          await (await fetch(image.src)).text(),
          'image/svg+xml',
        ).documentElement
        return {
          margins: [
            left,
            top,
            canvas.width - 1 - right,
            canvas.height - 1 - bottom,
          ],
          darkest,
          lightest,
          size: [image.naturalWidth, image.naturalHeight],
          declared: ['width', 'height'].map((name) =>
            Number(root.getAttribute(name)),
          ),
        }
      })
      // A drawing that reaches past the edge leaves no margin there.
      for (const margin of drawn.margins) {
        expect(margin).toBeGreaterThanOrEqual(12)
      }
      for (const [i, size] of drawn.size.entries()) {
        expect(Math.abs(size - drawn.declared[i])).toBeLessThanOrEqual(1)
      }
      // The ink and the shapes are the theme's: near-black on light grey, or
      // near-white on dark grey.
      if (theme === 'light') expect(drawn.darkest).toBeLessThan(40)
      else expect(drawn.lightest).toBeGreaterThan(230)
      if (theme === 'light') expect(drawn.lightest).toBeGreaterThan(230)
      else expect(drawn.darkest).toBeLessThan(50)
    })
  }
}

test('a theme switch repaints the picture without moving the page', async ({
  page,
}) => {
  await open(page)
  await show(page, `\`\`\`mermaid\n${DIAGRAMS.flowchart}\n\`\`\``)
  const picture = page.getByAltText('Mermaid diagram')
  await expect(picture).not.toHaveJSProperty('naturalWidth', 0)
  const heights = await page.evaluate(async () => {
    const figure = document.querySelector<HTMLElement>('[data-mermaid-diagram]')
    const before = figure?.querySelector('img')?.src
    const seen = new Set([figure?.offsetHeight])
    document.documentElement.dataset.theme = 'light'
    let frames = 0
    while (frames < 10) {
      await new Promise(requestAnimationFrame)
      seen.add(figure?.offsetHeight)
      if (figure?.querySelector('img')?.src !== before) frames++
    }
    return [...seen]
  })
  expect(heights).toHaveLength(1)
})
