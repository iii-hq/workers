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
const scene = (elements, more) =>
  JSON.stringify({
    type: 'excalidraw',
    version: 2,
    elements,
    appState: {},
    files: { file },
    ...more,
  })
const everything = [frame, picture, video, gist]

// An address in every place where a drawing's SVG repeats the scene's words.
const ARROW = `x),url(${STRANGER}/id.png`
const wordy = [
  place('shape', 300, {
    type: 'rectangle',
    strokeColor: `url(${STRANGER}/stroke.svg#x)`,
    backgroundColor: `url(${STRANGER}/fill.png)`,
  }),
  place(ARROW, 300, {
    type: 'arrow',
    y: 260,
    points: [
      [0, 0],
      [260, 120],
    ],
    startBinding: null,
    endBinding: null,
    startArrowhead: null,
    endArrowhead: 'arrow',
    lastCommittedPoint: null,
    elbowed: false,
    boundElements: [{ type: 'text', id: 'label' }],
  }),
  place('label', 400, {
    type: 'text',
    y: 310,
    width: 60,
    height: 25,
    text: 'ships',
    originalText: 'ships',
    fontSize: 20,
    fontFamily: 5,
    textAlign: 'center',
    verticalAlign: 'middle',
    containerId: ARROW,
    lineHeight: 1.25,
    autoResize: true,
  }),
]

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

/** Draws a box on an empty spot and gives the scene the board then saves. */
const drawBox = async (page) => {
  await page.mouse.click(1100, 700)
  await page.keyboard.press('r')
  await page.mouse.move(900, 600)
  await page.mouse.down()
  await page.mouse.move(960, 660, { steps: 4 })
  await page.mouse.up()
  await page.waitForFunction(() => window.saved.length > 0)
  return JSON.parse(await page.evaluate(() => window.saved.at(-1)))
}

test('a board opens and asks nobody', async () => {
  const { page, asked } = await openBoard(scene(everything))
  assert.deepEqual(asked, [])
  assert.equal(await page.locator('iframe').count(), 0)
  await page.getByText("This frame carries its own page. It doesn't run here.").waitFor()
  await page.getByText('www.youtube.com').waitFor()
  await page.getByText('gist.github.com').waitFor()
})

test('an embed loads after the tap, that one only', async () => {
  const twin = { ...video, id: 'twin', x: 600 }
  const { page, asked } = await openBoard(scene([...everything, twin]))
  const show = page.getByRole('button', { name: 'Show' })
  await show.first().click()
  await settle(page)
  assert.deepEqual(asked, ['https://www.youtube.com/embed/abc?enablejsapi=1'])
  assert.equal(await page.locator('iframe').count(), 1)
  assert.equal(await show.count(), 1)
})

test('the button works from the keyboard', async () => {
  const { page, asked } = await openBoard(scene(everything))
  await page.getByRole('button', { name: 'Show' }).focus()
  await page.keyboard.press('Enter')
  await settle(page)
  assert.equal(asked.length, 1)
})

test('a key pressed on the button is not a shortcut of the board', async () => {
  const { page } = await openBoard(scene(everything))
  const rectangle = page.getByTestId('toolbar-rectangle')
  await page.getByRole('button', { name: 'Show' }).focus()
  await page.keyboard.press('r')
  assert.equal(await rectangle.isChecked(), false)
  await page.mouse.click(1100, 700)
  await page.keyboard.press('r')
  assert.equal(await rectangle.isChecked(), true)
})

test('an embed that is a page with a script opens in a tab', async () => {
  const { page, asked } = await openBoard(scene([gist]))
  const tab = page.context().waitForEvent('page')
  await page.getByRole('button', { name: 'Open' }).click()
  assert.equal(await (await tab).evaluate(() => window.opener), null)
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

test('an embed loads from the host it names', async () => {
  const { page } = await openBoard(scene([video]))
  const moveTo = async (link, version) => {
    const moved = { ...video, link, version, versionNonce: version }
    await page.evaluate((s) => window.updateCanvas(s), scene([moved]))
    await settle(page)
  }
  await moveTo('https://a&b.stranger.example/', 2)
  await page.getByText('Nothing to show here').waitFor()
  assert.equal(await page.locator('.cv-held button').count(), 0)
  await moveTo('https://www.youtube.com&#64;stranger.example/embed', 3)
  const named = await page.locator('.cv-held__host').innerText()
  await page.getByRole('button', { name: 'Show' }).click()
  const loaded = await page.locator('iframe').getAttribute('src')
  assert.equal(new URL(loaded).host, named)
})

test("an element's link opens in a tab, and the page stays", async () => {
  const { page, asked } = await openBoard('')
  const here = page.url()
  const link = `${STRANGER}/?${here}`
  await page.evaluate(
    (s) => window.updateCanvas(s),
    scene([place('shape', 300, { type: 'rectangle', y: 200, link })]),
  )
  await settle(page)
  const board = await page.locator('canvas.interactive').boundingBox()
  const tab = page.context().waitForEvent('page')
  // The mark is above the element's right corner.
  await page.mouse.move(board.x + 568, board.y + 192)
  await page.mouse.down()
  await page.mouse.up()
  assert.equal(await (await tab).evaluate(() => window.opener), null)
  assert.deepEqual(asked, [link])
  assert.equal(page.url(), here)
})

test("a scene leaves the editor as the person's", async () => {
  const appState = {
    viewModeEnabled: true,
    openDialog: { name: 'help' },
    openSidebar: { name: 'default', tab: 'library' },
  }
  const { page } = await openBoard(scene(everything, { appState }))
  await page.getByTestId('toolbar-rectangle').waitFor({ state: 'attached' })
  assert.equal(await page.locator('.Modal, .sidebar').count(), 0)
})

test('renaming a frame asks nobody', async () => {
  const { page, asked } = await openBoard(
    scene([place('group', 300, { type: 'frame', name: 'Notes', y: 200 })], {
      appState: { viewBackgroundColor: `url(${STRANGER}/board.png)` },
    }),
  )
  await page.getByText('Notes', { exact: true }).dblclick()
  await page.locator('input:focus').waitFor()
  await settle(page)
  assert.deepEqual(asked, [])
})

test('a paste asks nobody', async () => {
  const { page, asked } = await openBoard('')
  await page.mouse.click(600, 400)
  await give(page, 'paste', {
    'text/plain': scene(everything, { type: 'excalidraw/clipboard' }),
  })
  await settle(page)
  assert.deepEqual(asked, [])
  await page.getByText("It doesn't run here").waitFor()
})

test("a copied page's text is pasted, and its picture is not", async () => {
  const { page, asked } = await openBoard('')
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write'])
  await page.evaluate(
    (html) =>
      navigator.clipboard.write([
        new ClipboardItem({ 'text/html': new Blob([html], { type: 'text/html' }) }),
      ]),
    `<p>Notes of the week</p><img src="${STRANGER}/html.png">`,
  )
  await page.mouse.click(600, 400)
  await page.keyboard.press('Control+v')
  await page.getByText('A picture from another site is not pasted').waitFor()
  await page.waitForFunction(() => window.saved.length > 0)
  const { elements } = JSON.parse(await page.evaluate(() => window.saved.at(-1)))
  assert.deepEqual(
    elements.map(({ text }) => text),
    ['Notes of the week'],
  )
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
  const item = (id, elements) => ({ id, status: 'unpublished', created: 1, elements })
  const library = {
    type: 'excalidrawlib',
    version: 2,
    libraryItems: [item('one', everything), item('two', wordy)],
  }
  await give(page, 'drop', JSON.stringify(library), 'shapes.excalidrawlib')
  const items = page.locator('.library-unit__active')
  await items.locator('img').nth(1).waitFor()
  await settle(page)
  assert.deepEqual(asked, [])
  for (const drawing of await items.locator('img').all()) {
    assert.ok(await drawing.evaluate((img) => img.decode().then(() => img.naturalWidth > 100)))
  }
  await items.first().click({ force: true })
  await settle(page)
  assert.deepEqual(asked, [])
  await page.getByText("It doesn't run here").waitFor()
})

test('a library item is dragged onto the board as its shapes', async () => {
  const { page, asked } = await openBoard('')
  page.on('dialog', (dialog) => dialog.accept())
  const elements = wordy
  const library = {
    type: 'excalidrawlib',
    version: 2,
    libraryItems: [{ id: 'item', status: 'unpublished', created: 1, elements }],
  }
  await give(page, 'drop', JSON.stringify(library), 'shapes.excalidrawlib')
  await page.locator('.library-unit__active img').waitFor()
  await page.locator('.library-unit__active').hover()
  await page.mouse.down()
  await page.mouse.move(500, 350, { steps: 8 })
  await page.mouse.move(400, 400, { steps: 4 })
  await page.mouse.up()
  await page.waitForFunction(() => window.saved.length > 0)
  const saved = JSON.parse(await page.evaluate(() => window.saved.at(-1)))
  assert.deepEqual(
    saved.elements.map(({ type }) => type),
    elements.map(({ type }) => type),
  )
  assert.deepEqual(asked, [])
})

test("what is selected shows in the library's panel and asks nobody", async () => {
  const { page, asked } = await openBoard(scene(wordy))
  await page.mouse.click(1100, 700)
  await page.keyboard.press('Control+a')
  await page.locator('.default-sidebar-trigger').click()
  const drawing = page.locator('.library-unit img')
  await drawing.waitFor()
  await settle(page)
  assert.deepEqual(asked, [])
  const before = await drawing.getAttribute('src')
  const changed = wordy.map((element) => ({ ...element, version: 2, versionNonce: 2, angle: 1 }))
  await page.evaluate((s) => window.updateCanvas(s), scene(changed))
  await settle(page)
  assert.notEqual(await drawing.getAttribute('src'), before)
  assert.deepEqual(asked, [])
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
  const saved = await drawBox(page)
  const byId = Object.fromEntries(saved.elements.map((element) => [element.id, element]))
  assert.equal(saved.elements.length, everything.length + 1)
  assert.deepEqual(byId.frame.customData, frame.customData)
  assert.equal(byId.picture.status, 'saved')
  assert.equal(byId.video.link, video.link)
  assert.equal(byId.gist.link, gist.link)
  assert.equal(saved.files.file.dataURL, file.dataURL)
})

test('a picture whose host has no plain name is saved as it was', async () => {
  const odd = { ...file, dataURL: 'https://a&b.stranger.example/picture.png' }
  const { page, asked } = await openBoard(scene([picture], { files: { file: odd } }))
  const saved = await drawBox(page)
  assert.equal(saved.elements.find(({ id }) => id === 'picture').status, 'saved')
  assert.equal(saved.files.file.dataURL, odd.dataURL)
  assert.deepEqual(asked, [])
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
