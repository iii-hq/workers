/**
 * What a canvas holds asks no other server until the person taps. Runs the
 * built assets: `pnpm build && pnpm test:browser`.
 */

import assert from 'node:assert/strict'
import { after, before, test } from 'node:test'
import { startBrowser } from './page.mjs'

const STRANGER = 'https://stranger.example'
const VIDEO = 'https://www.youtube.com/watch?v=abc'

let browser
before(async () => {
  browser = await startBrowser()
})
after(() => browser.close())

/** Longer than a board takes to draw its pictures and frames. */
const settle = (page) => page.waitForTimeout(1_500)

/** An element with every field, as excalidraw saves one. */
const place = (id, x, more) => ({
  id,
  x,
  y: 0,
  width: 260,
  height: 180,
  angle: 0,
  strokeColor: '#1e1e1e',
  backgroundColor: 'transparent',
  fillStyle: 'solid',
  strokeWidth: 1,
  strokeStyle: 'solid',
  roughness: 0,
  opacity: 100,
  groupIds: [],
  frameId: null,
  roundness: null,
  seed: 1,
  version: 1,
  versionNonce: 1,
  isDeleted: false,
  boundElements: null,
  updated: 1,
  link: null,
  locked: false,
  ...more,
})
const frame = place('frame', 0, {
  type: 'iframe',
  customData: {
    generationData: {
      status: 'done',
      html: `<img src="${STRANGER}/frame.png"><script>fetch('${STRANGER}/script')</script>`,
    },
  },
})
const picture = place('picture', 300, {
  type: 'image',
  fileId: 'file',
  status: 'saved',
  scale: [1, 1],
})
const video = place('video', 0, { type: 'embeddable', link: VIDEO, y: 220 })
const gist = place('gist', 300, {
  type: 'embeddable',
  link: 'https://gist.github.com/acme/0123456789abcdef0123456789abcdef',
  y: 220,
})
const file = {
  id: 'file',
  mimeType: 'image/png',
  dataURL: `${STRANGER}/picture.png`,
  created: 1,
}
const scene = (elements, type = 'excalidraw') =>
  JSON.stringify({ type, version: 2, elements, appState: {}, files: { file } })
const everything = [frame, picture, video, gist]

const openBoard = async (source) => {
  const { page, asked } = await browser.open()
  await page.evaluate((s) => window.openCanvas('freeform', s), source)
  await page.locator('canvas.interactive').waitFor()
  await settle(page)
  return { page, asked }
}

/** A paste or a drop on the board, with these contents. */
const give = (page, event, contents, name) =>
  page.locator('canvas.interactive').evaluate(
    (board, { event, contents, name }) => {
      const data = new DataTransfer()
      if (name) data.items.add(new File([contents], name, { type: 'application/json' }))
      else for (const [type, text] of Object.entries(contents)) data.setData(type, text)
      const at = { bubbles: true, cancelable: true, clientX: 600, clientY: 400 }
      if (event === 'drop') board.dispatchEvent(new DragEvent('drop', { ...at, dataTransfer: data }))
      else document.dispatchEvent(new ClipboardEvent('paste', { ...at, clipboardData: data }))
    },
    { event, contents, name },
  )

test('a board opens and asks nobody', async () => {
  const { page, asked } = await openBoard(scene(everything))
  assert.deepEqual(asked, [])
  assert.equal(await page.locator('iframe').count(), 0)
  await page.getByText("This frame carries its own page. It doesn't run here.").waitFor()
  await page.getByText('www.youtube.com').waitFor()
  await page.getByText('gist.github.com').waitFor()
})

test('an embed loads after the tap, that one only', async () => {
  const { page, asked } = await openBoard(scene(everything))
  await page.getByRole('button', { name: 'Show' }).click()
  await settle(page)
  assert.deepEqual(asked, ['https://www.youtube.com/embed/abc?enablejsapi=1'])
  assert.equal(await page.locator('iframe').count(), 1)
})

test('the button works from the keyboard', async () => {
  const { page, asked } = await openBoard(scene(everything))
  await page.getByRole('button', { name: 'Show' }).focus()
  await page.keyboard.press('Enter')
  await settle(page)
  assert.equal(asked.length, 1)
})

test('an embed that is a page with a script opens in a tab', async () => {
  const { page, asked } = await openBoard(scene([gist]))
  const tab = page.context().waitForEvent('page')
  await page.getByRole('button', { name: 'Open' }).click()
  await (await tab).close()
  assert.deepEqual(asked, [gist.link])
  assert.equal(await page.locator('iframe').count(), 0)
})

test('an update of an open board asks nobody', async () => {
  const { page, asked } = await openBoard(scene([video]))
  await page.getByRole('button', { name: 'Show' }).click()
  await settle(page)
  asked.length = 0
  const moved = { ...video, link: `${STRANGER}/embed`, version: 2, versionNonce: 2 }
  await page.evaluate((s) => window.updateCanvas(s), scene([frame, picture, moved]))
  await settle(page)
  await page.getByText('stranger.example').waitFor()
  await page.getByText("It doesn't run here").waitFor()
  assert.deepEqual(asked, [])
})

test('a paste asks nobody', async () => {
  const { page, asked } = await openBoard('')
  await page.mouse.click(600, 400)
  await give(page, 'paste', { 'text/plain': scene(everything, 'excalidraw/clipboard') })
  await settle(page)
  assert.deepEqual(asked, [])
  await page.getByText("It doesn't run here").waitFor()
  await give(page, 'paste', { 'text/html': `<p>Notes</p><img src="${STRANGER}/html.png">` })
  await settle(page)
  assert.deepEqual(asked, [])
})

test('a dropped scene asks nobody', async () => {
  const { page, asked } = await openBoard('')
  await give(page, 'drop', scene(everything), 'notes.excalidraw')
  await settle(page)
  assert.deepEqual(asked, [])
  await page.getByText("It doesn't run here").waitFor()
})

test('a dropped library asks nobody, and neither do its items', async () => {
  const { page, asked } = await openBoard('')
  page.on('dialog', (dialog) => dialog.accept())
  const library = {
    type: 'excalidrawlib',
    version: 2,
    libraryItems: [{ id: 'item', status: 'unpublished', created: 1, elements: everything }],
  }
  await give(page, 'drop', JSON.stringify(library), 'shapes.excalidrawlib')
  const item = page.locator('.library-unit__active').first()
  await item.locator('svg').waitFor()
  await settle(page)
  assert.deepEqual(asked, [])
  await item.click({ force: true })
  await settle(page)
  assert.deepEqual(asked, [])
  await page.getByText("It doesn't run here").waitFor()
})

test('exporting asks nobody', async () => {
  const { page, asked } = await openBoard(scene(everything))
  for (const format of ['svg', 'png']) {
    const download = page.waitForEvent('download')
    await page.getByRole('button', { name: format, exact: true }).click()
    await download
  }
  assert.deepEqual(asked, [])
})

test('saving keeps what the board holds back', async () => {
  const { page } = await openBoard(scene(everything))
  await page.mouse.click(1100, 700)
  await page.keyboard.press('r')
  await page.mouse.move(900, 600)
  await page.mouse.down()
  await page.mouse.move(960, 660, { steps: 4 })
  await page.mouse.up()
  await page.waitForFunction(() => window.saved.length > 0)
  const saved = JSON.parse(await page.evaluate(() => window.saved.at(-1)))
  const byId = Object.fromEntries(saved.elements.map((element) => [element.id, element]))
  assert.equal(saved.elements.length, everything.length + 1)
  assert.deepEqual(byId.frame.customData, frame.customData)
  assert.equal(byId.picture.status, 'saved')
  assert.equal(byId.video.link, video.link)
  assert.equal(byId.gist.link, gist.link)
  assert.equal(saved.files.file.dataURL, file.dataURL)
})

test('a picture whose bytes are in the scene is drawn', async () => {
  const blue = `data:image/svg+xml;base64,${Buffer.from('<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="#00f"/></svg>').toString('base64')}`
  const source = JSON.parse(scene([picture]))
  source.files.file = { ...file, mimeType: 'image/svg+xml', dataURL: blue }
  const { page } = await openBoard(JSON.stringify(source))
  const drawn = await page.locator('canvas.static').evaluate((board) => {
    const { data } = board.getContext('2d').getImageData(0, 0, board.width, board.height)
    for (let i = 0; i < data.length; i += 4) {
      if (data[i] < 20 && data[i + 1] < 20 && data[i + 2] > 230) return true
    }
    return false
  })
  assert.equal(drawn, true)
})

const DIAGRAMS = {
  "a node's picture": `flowchart TD\n A@{ img: "${STRANGER}/a.png", label: "x", w: 60, h: 60 }`,
  'labels as HTML': `%%{init: {"flowchart": {"htmlLabels": true}, "htmlLabels": true}}%%\nflowchart TD\n A["<img src='${STRANGER}/a.png'>"]`,
  "an actor's icon": `sequenceDiagram\n participant A\n properties A: {"icon": "${STRANGER}/a.png"}\n A->>A: x`,
  "a block's style": `block-beta\n a["x"]\n style a fill:url(${STRANGER}/a.png)`,
}
const FLOW = 'flowchart LR\n A[Order placed] --> B[Ship it]'

for (const [part, source] of Object.entries(DIAGRAMS)) {
  test(`a diagram asks nobody: ${part}`, async () => {
    const { page, asked } = await browser.open()
    for (const running of [false, true]) {
      await page.evaluate(([s, r]) => window.showCall(s, r), [source, running])
      await settle(page)
    }
    await page.evaluate((s) => window.openCanvas('mermaid', s), source)
    await settle(page)
    assert.deepEqual(asked, [])
  })

  test(`the same text pasted on a board asks nobody: ${part}`, async () => {
    const { page, asked } = await openBoard('')
    await page.mouse.click(600, 400)
    await give(page, 'paste', { 'text/plain': source })
    await settle(page)
    assert.deepEqual(asked, [])
  })
}

test('a diagram shows as a picture, in the chat card and on the page', async () => {
  const { page } = await browser.open()
  const drawn = async (picture) => {
    await picture.waitFor()
    assert.ok(await picture.evaluate((img) => img.decode().then(() => img.naturalWidth > 100)))
    // Mermaid's own document is the only other place with a drawing in it.
    assert.equal(await page.locator('svg[id^="cv-"], svg[id^="canvas-"]').count(), 0)
  }
  await page.evaluate((s) => window.showCall(s, false), FLOW)
  await drawn(page.getByRole('img', { name: 'Order flow' }))
  await page.evaluate((s) => window.openCanvas('mermaid', s), FLOW)
  await drawn(page.getByRole('img', { name: 'Order flow' }))
})

test('a diagram exports, and pastes on a board as its shapes', async () => {
  const { page } = await browser.open()
  await page.evaluate((s) => window.openCanvas('mermaid', s), FLOW)
  await page.getByRole('img', { name: 'Order flow' }).waitFor()
  for (const format of ['svg', 'png']) {
    const download = page.waitForEvent('download')
    await page.getByRole('button', { name: format, exact: true }).click()
    await download
  }
  const board = await openBoard('')
  await board.page.mouse.click(600, 400)
  await give(board.page, 'paste', { 'text/plain': FLOW })
  await board.page.waitForFunction(() => window.saved.length > 0)
  const { elements } = JSON.parse(await board.page.evaluate(() => window.saved.at(-1)))
  const texts = elements.filter(({ type }) => type === 'text').map(({ text }) => text)
  assert.deepEqual(texts.sort(), ['Order placed', 'Ship it'])
})
