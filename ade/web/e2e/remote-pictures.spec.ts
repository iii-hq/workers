/// <reference lib="dom" />

import { expect, type Page, test } from '@playwright/test'
import { ADE, buildPage, open, show } from './markdown-page'

// Only a browser says what a reply makes it fetch.
const STRANGER = 'https://stranger.example'

// One build for the file: the tests share a worker.
test.describe.configure({ mode: 'default' })
test.use({ channel: process.env.CONSOLE_E2E_BROWSER_CHANNEL, video: 'off' })

test.beforeAll(async () => {
  test.setTimeout(240_000)
  await buildPage()
})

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
  'an escaped url()': `block-beta\n a["x"]\n style a fill:u\\72l(${STRANGER}/a.png)`,
  'HTML in a label': `flowchart TD\n A["<img src=${STRANGER}/a.png onerror=alert(1)><script>alert(1)</script>"]`,
  'its links': `flowchart TD\n A[x]\n click A "javascript:alert(1)"\n B[y]\n click B "${STRANGER}/b"`,
  'its font': `%%{init: {"fontFamily": "x;background:url(${STRANGER}/f.png)", "themeVariables": {"fontFamily": "url(${STRANGER}/g)"}}}%%\nflowchart TD\n A[x]`,
  'its title': `---\ntitle: "\\"><image href='${STRANGER}/a.png'/>"\n---\nflowchart TD\n A[x]`,
  'its palette': `%%{init: {"theme":"base","themeVariables": {"pie1": "url(${STRANGER}/a.png)", "pie2":"red;background:url(${STRANGER}/b)"}}}%%\npie\n "a": 1\n "b": 2`,
  'an icon': 'architecture-beta\n service db(logos:aws)[DB]',
}

for (const [part, source] of Object.entries(DIAGRAMS)) {
  test(`a diagram asks nobody: ${part}`, async ({ page }) => {
    const left = await open(page)
    await show(page, `\`\`\`mermaid\n${source}\n\`\`\``)
    // Drawn: a refused source would ask nobody either, and prove nothing.
    await expect(page.getByAltText('Mermaid diagram')).toBeVisible()
    await settle(page)
    expect(left).toEqual([])

    // Nor does the picture's own markup, saved and opened as a page: text that
    // looks like markup is still text.
    const asking = await page.evaluate(async () => {
      const picture = document.querySelector<HTMLImageElement>(
        '[data-mermaid-diagram] img',
      )
      if (!picture) return ['no picture']
      const svg = new DOMParser().parseFromString(
        await (await fetch(picture.src)).text(),
        'image/svg+xml',
      )
      return [...svg.querySelectorAll('*')].flatMap((node) => [
        ...(/^(script|style|a|image|foreignObject|iframe|use|parsererror)$/i.test(
          node.localName,
        )
          ? [node.localName]
          : []),
        ...[...node.attributes]
          .filter(
            ({ name, value }) =>
              /^on|href$|^src/i.test(name) || /url\((?!#)|\\/i.test(value),
          )
          .map(({ name, value }) => `${name}=${value}`),
      ])
    })
    expect(asking).toEqual([])
  })
}

test('a diagram with a colour that cannot be read spoils no other one', async ({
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
  const pictures = page.getByAltText('Mermaid diagram')
  await expect(pictures).toHaveCount(2)
  await expect
    .poll(() =>
      pictures.evaluateAll((all) =>
        all.map((one) => (one as HTMLImageElement).naturalWidth > 0),
      ),
    )
    .toEqual([true, true])
})
