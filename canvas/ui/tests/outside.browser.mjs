/**
 * What a canvas holds asks no other server until the person taps. Runs the
 * built assets: `pnpm build && pnpm test:browser`.
 */

import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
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

/** The picture is there and the browser can read it. */
const decoded = async (picture) => {
  await picture.waitFor()
  assert.ok(await picture.evaluate((img) => img.decode().then(() => img.naturalWidth > 0)))
}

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
    `<p>Notes of the week</p><p>Two ships</p><img src="${STRANGER}/html.png">`,
  )
  await page.mouse.click(600, 400)
  await page.keyboard.press('Control+v')
  await page.waitForFunction(() => window.saved.length > 0)
  await page.getByText('Pictures were left out').waitFor()
  const { elements } = JSON.parse(await page.evaluate(() => window.saved.at(-1)))
  assert.deepEqual(
    elements.map(({ text }) => text),
    ['Notes of the week', 'Two ships'],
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

test('a library drawing is shown whatever its text holds', async () => {
  const { page } = await openBoard('')
  page.on('dialog', (dialog) => dialog.accept())
  const text = 'ships \u001b[31m\ud83d'
  const elements = [{ ...wordy.at(-1), containerId: null, text, originalText: text }]
  const library = {
    type: 'excalidrawlib',
    version: 2,
    libraryItems: [{ id: 'item', status: 'unpublished', created: 1, elements }],
  }
  await give(page, 'drop', JSON.stringify(library), 'shapes.excalidrawlib')
  await decoded(page.locator('.library-unit__active img'))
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

/** A line on the board in one of the editor's fonts. */
const line = (id, y, fontFamily, words) => {
  const more = { y, fontFamily, containerId: null, text: words, originalText: words, height: 25 }
  return { ...wordy.at(-1), id, x: 300, ...more }
}

/** The board's SVG and the families whose fonts are inside it. */
const exportSvg = async (page) => {
  const exported = page.waitForEvent('download')
  await page.getByRole('button', { name: 'svg', exact: true }).click()
  const svg = await readFile(await (await exported).path(), 'utf8')
  const inside = svg.matchAll(/font-family: ([^;]+);\s*src: url\(data:font\/woff2/g)
  return { svg, fonts: new Set([...inside].map(([, family]) => family.replaceAll('"', ''))) }
}

test('a board draws and exports in fonts the worker serves', async () => {
  const families = {
    1: 'Virgil',
    3: 'Cascadia',
    5: 'Excalifont',
    6: 'Nunito',
    7: 'Lilita One',
    8: 'Comic Shanns',
  }
  const { page, asked } = await openBoard(
    scene([
      ...Object.keys(families).map((id) => line(`font-${id}`, id * 40, Number(id), 'ships')),
      line('chinese', 380, 5, '\u8ba2\u5355'),
    ]),
  )
  const faces = await page.evaluate(() =>
    [...document.fonts].map(({ family, status }) => `${family.replaceAll('"', '')}: ${status}`),
  )
  for (const family of ['Assistant', ...Object.values(families)]) {
    assert.ok(faces.includes(`${family}: loaded`), `${family} is not loaded`)
  }
  assert.ok(!faces.some((face) => /error|Xiaolai/.test(face)))

  const { svg, fonts } = await exportSvg(page)
  assert.deepEqual(fonts, new Set(Object.values(families)))
  assert.ok(!svg.includes('url(http'))
  assert.deepEqual(asked, [])
  assert.deepEqual(browser.missing, [])
})

test('an exported board names no address for a font that did not come', async () => {
  const { page } = await openBoard(scene([line('code', 0, 3, 'ships'), line('hand', 40, 5, 'sails')]))
  await page.route('**/fonts/Cascadia/**', (route) => route.abort())
  const { svg, fonts } = await exportSvg(page)
  assert.deepEqual(fonts, new Set(['Excalifont']))
  assert.equal(svg.match(/url\((?!data:)[^)]*/g), null)
  assert.match(svg, />ships</)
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
const TITLED = FLOW.replace('\n', '\n accTitle: From cart to door\n accDescr: Two steps.\n')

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
    await decoded(picture)
    // Mermaid's own document is the only other place with a drawing in it.
    assert.equal(await page.locator('svg[id^="cv-"], svg[id^="canvas-"]').count(), 0)
  }
  for (const [name, source] of [
    ['Order flow: flowchart diagram', FLOW],
    ['Order flow: From cart to door. Two steps.', TITLED],
  ]) {
    const picture = page.getByRole('img', { name, exact: true })
    await page.evaluate((s) => window.showCall(s, false), source)
    await drawn(page.locator('.canvas-call__diagram').locator(picture))
    await page.evaluate((s) => window.openCanvas('mermaid', s), source)
    await drawn(page.locator('.cv-preview').locator(picture))
  }
})

const HARD_TEXT = {
  // Mermaid shortens a name that doesn't fit, and can cut an emoji in half.
  'an emoji cut in half': `treemap-beta\n${[0, 1, 2, 3, 4, 5, 6, 7, 8, 9]
    .map((i) => ` "${'i'.repeat(i)}${'\u{1f680}'.repeat(40)}"\n  "Order ${i}": 7`)
    .join('\n')}`,
  'half an emoji': 'flowchart LR\n A["ship \ud83d it"] --> B',
  'a control character': 'flowchart LR\n A["\u001b[31mred"] --> B',
}

for (const [what, source] of Object.entries(HARD_TEXT)) {
  test(`a diagram is shown whatever its text holds: ${what}`, async () => {
    const { page } = await browser.open()
    // A script's argument can't hold half an emoji.
    const show = (script) => page.evaluate(`{ const s = ${JSON.stringify(source)}; ${script} }`)
    await show('window.showCall(s, false)')
    await decoded(page.locator('.canvas-call__diagram img'))
    await show("window.openCanvas('mermaid', s)")
    await decoded(page.locator('.cv-picture'))
  })
}

test("a diagram draws itself in, and ends with the diagram's own dots", async () => {
  const { page } = await browser.open()
  await page.evaluate((s) => window.showCall(s, false), 'flowchart LR\n A -.-> B')
  const src = await page.getByRole('img', { name: 'Order flow' }).getAttribute('src')
  await page.setContent(decodeURIComponent(src.slice(src.indexOf(',') + 1)))
  const edge = await page.evaluate(() => {
    const edge = document.querySelector('.edge-pattern-dotted')
    const dashes = () => Number.parseFloat(getComputedStyle(edge).strokeDasharray)
    const length = edge.getTotalLength()
    const during = dashes()
    for (const animation of document.getAnimations()) animation.finish()
    return { length, during, after: dashes() }
  })
  assert.ok(Math.abs(edge.during - edge.length) < 1, JSON.stringify(edge))
  assert.ok(edge.after < 10, JSON.stringify(edge))
})

test('a wide diagram is drawn for the width of a phone', async () => {
  const { page } = await browser.open()
  await page.setViewportSize({ width: 390, height: 800 })
  const gantt = 'gantt\n dateFormat YYYY-MM-DD\n section Order\n Pack :a, 2026-12-01, 3d'
  await page.evaluate((s) => window.showCall(s, false), gantt)
  const picture = page.getByRole('img', { name: 'Order flow' })
  await decoded(picture)
  assert.ok((await picture.evaluate((img) => img.naturalWidth)) <= 390)
})

test('a colour Mermaid cannot read spoils no other diagram', async () => {
  const bad = `%%{init: {"theme": "base", "themeVariables": {"primaryColor": "brand"}}}%%\n${FLOW}`
  const { page } = await browser.open()
  const picture = page.getByRole('img', { name: 'Order flow' })
  const card = (source) => page.evaluate((s) => window.showCall(s, false), source)
  const diagram = (source) => page.evaluate((s) => window.openCanvas('mermaid', s), source)
  for (const show of [card, diagram]) {
    await show(bad)
    await page.getByText('Unsupported color format').waitFor()
    await show(FLOW)
    await picture.waitFor()
  }
  const editor = page.getByRole('textbox')
  await editor.fill(bad)
  await page.getByText('Unsupported color format').waitFor()
  await editor.fill(FLOW)
  await page.getByText('Unsupported color format').waitFor({ state: 'detached' })
  await diagram(bad)
  await page.getByText('Unsupported color format').waitFor()
  await diagram(FLOW)
  const download = page.waitForEvent('download')
  await page.getByRole('button', { name: 'svg', exact: true }).click()
  await download
})

const EXPORTS = {
  flowchart: FLOW,
  'a link': `${FLOW}\n click A "${STRANGER}/order?a=1&b=2"`,
  C4: 'C4Context\n Person(a, "Mira", "Orders")\n System(b, "Shop", "Ships")\n Rel(a, b, "asks")',
  kanban: 'kanban\n todo[To do]\n  pack[Pack the order]',
}

for (const [kind, source] of Object.entries(EXPORTS)) {
  test(`a diagram exports as a file that opens: ${kind}`, async () => {
    const { page, asked } = await browser.open()
    await page.evaluate((s) => window.openCanvas('mermaid', s), source)
    await page.getByRole('img', { name: 'Order flow' }).waitFor()
    for (const format of ['svg', 'png']) {
      const download = page.waitForEvent('download')
      await page.getByRole('button', { name: format, exact: true }).click()
      const file = await readFile(await (await download).path())
      const url = `data:image/${format === 'svg' ? 'svg+xml' : 'png'};base64,${file.toString('base64')}`
      const width = await page.evaluate(async (src) => {
        const image = Object.assign(new Image(), { src })
        await image.decode()
        return image.naturalWidth
      }, url)
      assert.ok(width > 100, `${format}: ${width}`)
      if (format === 'svg') assert.ok(!file.includes('cv-stroke'))
    }
    assert.deepEqual(asked, [])
  })
}

test('a diagram pastes on a board as its shapes', async () => {
  const board = await openBoard('')
  await board.page.mouse.click(600, 400)
  await give(board.page, 'paste', { 'text/plain': FLOW })
  await board.page.waitForFunction(() => window.saved.length > 0)
  const { elements } = JSON.parse(await board.page.evaluate(() => window.saved.at(-1)))
  const texts = elements.filter(({ type }) => type === 'text').map(({ text }) => text)
  assert.deepEqual(texts.sort(), ['Order placed', 'Ship it'])
})
